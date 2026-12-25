//! Translation-validation oracle for the MIR optimizer (plan RG-03 / CO-3).
//!
//! The optimizer's own validator (`glyim_mir::validate::validate_body`)
//! proves each pass keeps a body *well-formed*; it says nothing about
//! whether the optimized body still *computes the same thing*. This module
//! is the semantic check behind the optimizer-validity gate: given a MIR
//! body before and after optimization it interprets both with the canonical
//! interpreter and classifies the pair as
//!
//! * [`TvVerdict::Valid`] — both terminate with the same return value;
//! * [`TvVerdict::Violation`] — the optimizer changed observable behaviour
//!   (a miscompile);
//! * [`TvVerdict::Unknown`] — the oracle could not decide (an interpreter
//!   error on both sides, a non-scalar result, …), tracked rather than
//!   silently counted as a pass.
//!
//! [`MirBodyGen`] is the deterministic MIR-body generator the gate's
//! "generated MIR bodies" clause quantifies over: a pure function of a
//! [`SmithRng`] seed producing closed, well-typed, well-formed MIR bodies
//! (straight-line scalar arithmetic, dead stores that DCE should erase,
//! and const-conditioned diamonads that constant propagation/CFG
//! simplification should collapse). Because the bodies are closed, one
//! interpretation of each side is a complete semantic check of that body,
//! not a sample.

use glyim_core::primitives::{BinOp, IntTy, Mutability};
use glyim_core::{CrateId, DefId, LocalDefId};
use glyim_mir::{
    BasicBlockData, BasicBlockIdx, Body, LocalDecl, LocalIdx, MirConst, MirConstKind, Operand,
    Place, Rvalue, SourceInfo, Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind,
};
use glyim_mir_interp::{InterpValue, Interpreter};
use glyim_span::Span;
use glyim_type::{Ty, TyCtx, TyCtxMut, TyKind};

use glyim_smith::SmithRng;

/// Verdict for one translation-validation check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TvVerdict {
    /// The optimized body is observationally equivalent to its input.
    Valid,
    /// The optimizer changed observable behaviour (or failed to produce a
    /// well-formed optimized body).
    Violation(String),
    /// The oracle could not decide; tracked as the unknown rate.
    Unknown(String),
}

/// One validation result: whether the optimizer changed the body at all
/// (for the non-vacuity count) plus the semantic verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TvOutcome {
    /// Whether the optimized body's structural fingerprint differs from the
    /// input's (the same non-vacuity signal [`glyim_opt::PassStats`] uses).
    pub changed: bool,
    /// The semantic verdict.
    pub verdict: TvVerdict,
}

/// Accumulated counts of one validation run. `samples` keeps the first few
/// violating/unknown labels so a failing run reports something actionable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TvTotals {
    /// Bodies checked.
    pub bodies: u64,
    /// Bodies the optimizer structurally changed.
    pub changed: u64,
    /// Bodies where the optimizer changed behaviour.
    pub violations: u64,
    /// Bodies the oracle could not decide.
    pub unknowns: u64,
    /// Up to 8 violating/unknown labels for diagnostics.
    pub samples: Vec<String>,
}

impl TvTotals {
    /// Fold one validation outcome into the totals.
    pub fn record(&mut self, outcome: &TvOutcome, label: &str) {
        self.bodies += 1;
        if outcome.changed {
            self.changed += 1;
        }
        match &outcome.verdict {
            TvVerdict::Valid => {}
            TvVerdict::Violation(reason) => {
                self.violations += 1;
                if self.samples.len() < 8 {
                    self.samples.push(format!("{label}: violation: {reason}"));
                }
            }
            TvVerdict::Unknown(reason) => {
                self.unknowns += 1;
                if self.samples.len() < 8 {
                    self.samples.push(format!("{label}: unknown: {reason}"));
                }
            }
        }
    }
}

/// Validate the full `-O{opt_level}` optimizer pipeline on one body: run
/// `body` through [`glyim_opt::optimize_at_level`], then compare the
/// pre-opt and post-opt semantics with [`validate_pair`].
pub fn validate_optimization(ctx: &TyCtx, body: &Body, opt_level: u8) -> TvOutcome {
    let before_fingerprint = fingerprint(body);
    let optimized =
        match glyim_opt::optimize_at_level(ctx, std::sync::Arc::new(body.clone()), opt_level) {
            Ok(optimized) => optimized.body,
            Err(err) => {
                return TvOutcome {
                    changed: false,
                    verdict: TvVerdict::Violation(format!("optimizer rejected the body: {err:?}")),
                };
            }
        };
    let changed = fingerprint(&optimized) != before_fingerprint;
    let verdict = validate_pair(ctx, body, &optimized);
    TvOutcome { changed, verdict }
}

/// Compare `before` and `after` by interpreting both with the canonical
/// MIR interpreter.
pub fn validate_pair(ctx: &TyCtx, before: &Body, after: &Body) -> TvVerdict {
    let lhs = run_scalar(ctx, before);
    let rhs = run_scalar(ctx, after);
    match (lhs, rhs) {
        (Ok(a), Ok(b)) if values_equal(&a, &b) => TvVerdict::Valid,
        (Ok(a), Ok(b)) => TvVerdict::Violation(format!("return value changed: {a:?} -> {b:?}")),
        (Err(a), Err(b)) if a == b => {
            TvVerdict::Unknown(format!("both sides failed identically: {a}"))
        }
        (Err(a), Err(b)) => TvVerdict::Violation(format!("error changed: {a} -> {b}")),
        (Ok(a), Err(b)) => {
            TvVerdict::Violation(format!("pre-opt returned {a:?}, post-opt failed: {b}"))
        }
        (Err(a), Ok(b)) => {
            TvVerdict::Violation(format!("pre-opt failed ({a}), post-opt returned {b:?}"))
        }
    }
}

fn run_scalar(ctx: &TyCtx, body: &Body) -> Result<InterpValue, String> {
    let mut interp = Interpreter::new(ctx);
    interp.step_limit = 10_000;
    interp.run_body(body).map_err(|err| format!("{err:?}"))?;
    interp
        .get_return_value()
        .ok_or_else(|| "no return value".to_string())
}

fn values_equal(a: &InterpValue, b: &InterpValue) -> bool {
    match (a, b) {
        (InterpValue::Int(x), InterpValue::Int(y)) => x == y,
        (InterpValue::Uint(x), InterpValue::Uint(y)) => x == y,
        (InterpValue::Bool(x), InterpValue::Bool(y)) => x == y,
        (InterpValue::Unit, InterpValue::Unit) => true,
        (InterpValue::Float(x), InterpValue::Float(y)) => x.to_bits() == y.to_bits(),
        (InterpValue::String(x), InterpValue::String(y)) => x == y,
        _ => false,
    }
}

/// Structural fingerprint used for the non-vacuity (`changed`) count:
/// block count, statement count, and constant-operand count.
#[must_use]
pub fn fingerprint(body: &Body) -> (usize, usize, usize) {
    let mut statements = 0usize;
    let mut constants = 0usize;
    for block in body.basic_blocks.iter() {
        statements += block.statements.len();
        for statement in &block.statements {
            if let StatementKind::Assign(_, rvalue) = &statement.kind {
                constants += rvalue_constants(rvalue);
            }
        }
        constants += terminator_constants(&block.terminator.kind);
    }
    (body.basic_blocks.len(), statements, constants)
}

fn operand_constants(operand: &Operand) -> usize {
    usize::from(matches!(operand, Operand::Constant(_)))
}

fn rvalue_constants(rvalue: &Rvalue) -> usize {
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(_, op) => operand_constants(op),
        Rvalue::BinaryOp(_, ops) => operand_constants(&ops[0]) + operand_constants(&ops[1]),
        _ => 0,
    }
}

fn terminator_constants(kind: &TerminatorKind) -> usize {
    match kind {
        TerminatorKind::SwitchInt { discr, .. } => operand_constants(discr),
        TerminatorKind::Assert { cond, .. } => operand_constants(cond),
        _ => 0,
    }
}

/// Deterministic MIR-body generator for translation validation: a pure
/// function of an [`SmithRng`] seed.
pub struct MirBodyGen {
    rng: SmithRng,
    i32_ty: Ty,
    bool_ty: Ty,
    index: u64,
}

impl MirBodyGen {
    /// Create a generator seeded with `seed`, minting the scalar types it
    /// needs into `ctx`.
    pub fn new(seed: u64, ctx: &mut TyCtxMut) -> Self {
        Self {
            rng: SmithRng::new(seed),
            i32_ty: ctx.mk_ty(TyKind::Int(IntTy::I32)),
            bool_ty: ctx.bool_ty(),
            index: 0,
        }
    }

    /// Generate the next closed, well-formed MIR body.
    pub fn next_body(&mut self) -> Body {
        let index = self.index;
        self.index += 1;
        let n_locals = 3 + self.rng.below(3) as usize;
        let diamond = self.rng.chance(35);
        let mut types: Vec<Ty> = Vec::with_capacity(n_locals);
        types.push(self.i32_ty);
        for local in 1..n_locals {
            if (diamond && local == 1) || self.rng.chance(30) {
                types.push(self.bool_ty);
            } else {
                types.push(self.i32_ty);
            }
        }

        let mut init_statements: Vec<Statement> = Vec::new();
        let mut available_i32: Vec<LocalIdx> = Vec::new();
        let mut available_bool: Vec<LocalIdx> = Vec::new();
        for (local, ty) in types.iter().enumerate().skip(1) {
            let dest = LocalIdx::from_usize(local);
            if *ty == self.bool_ty {
                if !available_bool.is_empty() && self.rng.chance(30) {
                    let op = if self.rng.chance(50) {
                        BinOp::And
                    } else {
                        BinOp::Or
                    };
                    let lhs = self.bool_operand(&available_bool);
                    let rhs = self.bool_operand(&available_bool);
                    init_statements.push(self.assign(dest, Rvalue::binary_op(op, lhs, rhs)));
                } else if self.rng.chance(50) {
                    let oper = self.bool_const_operand();
                    init_statements.push(self.assign(dest, Rvalue::Use(oper)));
                } else {
                    let (op, lhs, rhs) = self.random_comparison(&available_i32);
                    init_statements.push(self.assign(dest, Rvalue::binary_op(op, lhs, rhs)));
                }
                available_bool.push(dest);
            } else {
                let rvalue = self.random_i32_rvalue(&available_i32);
                init_statements.push(self.assign(dest, rvalue));
                available_i32.push(dest);
            }
        }

        let owner = DefId::new(
            CrateId::from_usize(0),
            LocalDefId::from_usize(index as usize),
        );
        let return_ty = self.i32_ty;

        if diamond {
            let cond = if let Some(local) = available_bool.first().copied() {
                self.copy(local)
            } else {
                self.bool_const_operand()
            };
            let then_rvalue = self.random_i32_rvalue(&available_i32);
            let then_stmt = self.assign(LocalIdx::from_usize(0), then_rvalue);
            let else_rvalue = self.random_i32_rvalue(&available_i32);
            let else_stmt = self.assign(LocalIdx::from_usize(0), else_rvalue);
            let blocks = vec![
                BasicBlockData {
                    statements: init_statements,
                    terminator: Terminator {
                        kind: TerminatorKind::SwitchInt {
                            discr: cond,
                            switch_ty: self.bool_ty,
                            targets: SwitchTargets::new(
                                Box::new([(0, BasicBlockIdx::from_usize(2))]),
                                BasicBlockIdx::from_usize(1),
                            ),
                        },
                        source_info: SourceInfo::new(Span::DUMMY),
                    },
                },
                BasicBlockData {
                    statements: vec![then_stmt],
                    terminator: Terminator {
                        kind: TerminatorKind::Goto {
                            target: BasicBlockIdx::from_usize(3),
                        },
                        source_info: SourceInfo::new(Span::DUMMY),
                    },
                },
                BasicBlockData {
                    statements: vec![else_stmt],
                    terminator: Terminator {
                        kind: TerminatorKind::Goto {
                            target: BasicBlockIdx::from_usize(3),
                        },
                        source_info: SourceInfo::new(Span::DUMMY),
                    },
                },
                BasicBlockData {
                    statements: Vec::new(),
                    terminator: Terminator {
                        kind: TerminatorKind::Return,
                        source_info: SourceInfo::new(Span::DUMMY),
                    },
                },
            ];
            self.finish_body(owner, types, blocks, return_ty)
        } else {
            let final_rvalue = self.random_i32_rvalue(&available_i32);
            let final_stmt = self.assign(LocalIdx::from_usize(0), final_rvalue);
            init_statements.push(final_stmt);
            let blocks = vec![BasicBlockData {
                statements: init_statements,
                terminator: Terminator {
                    kind: TerminatorKind::Return,
                    source_info: SourceInfo::new(Span::DUMMY),
                },
            }];
            self.finish_body(owner, types, blocks, return_ty)
        }
    }

    fn finish_body(
        &self,
        owner: DefId,
        types: Vec<Ty>,
        blocks: Vec<BasicBlockData>,
        return_ty: Ty,
    ) -> Body {
        let locals = types
            .into_iter()
            .map(|ty| LocalDecl {
                ty,
                mutability: Mutability::Not,
                source_info: SourceInfo::new(Span::DUMMY),
            })
            .collect::<Vec<_>>();
        Body {
            owner,
            basic_blocks: glyim_core::arena::IndexVec::from_vec(blocks),
            locals: glyim_core::arena::IndexVec::from_vec(locals),
            arg_count: 0,
            return_ty,
            span: Span::DUMMY,
            var_debug_info: Vec::new(),
        }
    }

    fn assign(&self, dest: LocalIdx, rvalue: Rvalue) -> Statement {
        Statement {
            kind: StatementKind::Assign(Place::new(dest), rvalue),
            source_info: SourceInfo::new(Span::DUMMY),
        }
    }

    fn copy(&self, local: LocalIdx) -> Operand {
        Operand::Copy(Place::new(local))
    }

    fn i32_const_operand(&mut self) -> Operand {
        Operand::Constant(MirConst {
            kind: MirConstKind::Int(i128::from(self.rng.range(-8, 8))),
            ty: self.i32_ty,
            span: Span::DUMMY,
        })
    }

    fn bool_const_operand(&mut self) -> Operand {
        Operand::Constant(MirConst {
            kind: MirConstKind::Bool(self.rng.chance(50)),
            ty: self.bool_ty,
            span: Span::DUMMY,
        })
    }

    fn i32_operand(&mut self, available: &[LocalIdx]) -> Operand {
        if available.is_empty() || self.rng.chance(45) {
            self.i32_const_operand()
        } else {
            let local = available[self.rng.below(available.len() as u64) as usize];
            self.copy(local)
        }
    }

    fn bool_operand(&mut self, available: &[LocalIdx]) -> Operand {
        if available.is_empty() || self.rng.chance(45) {
            self.bool_const_operand()
        } else {
            let local = available[self.rng.below(available.len() as u64) as usize];
            self.copy(local)
        }
    }

    fn random_i32_rvalue(&mut self, available: &[LocalIdx]) -> Rvalue {
        if self.rng.chance(35) {
            return Rvalue::Use(self.i32_operand(available));
        }
        let op = *self.rng.choose(&[
            BinOp::Add,
            BinOp::Sub,
            BinOp::Mul,
            BinOp::BitXor,
            BinOp::BitAnd,
            BinOp::BitOr,
        ]);
        let lhs = self.i32_operand(available);
        let rhs = self.i32_operand(available);
        Rvalue::binary_op(op, lhs, rhs)
    }

    fn random_comparison(&mut self, available: &[LocalIdx]) -> (BinOp, Operand, Operand) {
        let op = *self.rng.choose(&[
            BinOp::Eq,
            BinOp::Ne,
            BinOp::Lt,
            BinOp::Gt,
            BinOp::LtEq,
            BinOp::GtEq,
        ]);
        let lhs = self.i32_operand(available);
        let rhs = self.i32_operand(available);
        (op, lhs, rhs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::with_fresh_ty_ctx;

    fn fresh_generator(seed: u64) -> (TyCtx, MirBodyGen) {
        let (ctx, generator) = with_fresh_ty_ctx(|ctx| MirBodyGen::new(seed, ctx));
        (ctx, generator)
    }

    #[test]
    fn generated_bodies_are_well_formed_and_deterministic() {
        let (ctx, mut a) = fresh_generator(7);
        let (_, mut b) = fresh_generator(7);
        for index in 0..64 {
            let body_a = a.next_body();
            let body_b = b.next_body();
            assert_eq!(
                format!("{body_a:?}"),
                format!("{body_b:?}"),
                "seed must be deterministic"
            );
            glyim_mir::validate::validate_body(&ctx, &body_a)
                .unwrap_or_else(|errs| panic!("generated body {index} ill-formed: {errs:?}"));
            let outcome = validate_optimization(&ctx, &body_a, 2);
            assert!(
                matches!(outcome.verdict, TvVerdict::Valid),
                "generated body {index}: {:?}",
                outcome.verdict
            );
        }
    }

    #[test]
    fn a_semantic_change_is_a_violation() {
        let (ctx, mut generator) = fresh_generator(11);
        let before = generator.next_body();
        let mut after = before.clone();
        // Force a different return value by rewriting the last straight-line
        // assignment's RHS to a fresh constant. Find the first block's final
        // assignment to local 0 and replace it.
        let block = after
            .basic_blocks
            .get_mut(BasicBlockIdx::from_usize(0))
            .expect("block 0");
        let mut rewrote = false;
        for statement in &mut block.statements {
            if let StatementKind::Assign(place, _) = &statement.kind {
                if place.local == LocalIdx::from_usize(0) {
                    statement.kind = StatementKind::Assign(
                        Place::new(LocalIdx::from_usize(0)),
                        Rvalue::Use(Operand::Constant(MirConst {
                            kind: MirConstKind::Int(999_999),
                            ty: generator.i32_ty,
                            span: Span::DUMMY,
                        })),
                    );
                    rewrote = true;
                }
            }
        }
        if !rewrote {
            // Diamond path: the return is written in blocks 1/2.
            for block in after.basic_blocks.iter_mut() {
                for statement in &mut block.statements {
                    if let StatementKind::Assign(place, _) = &statement.kind {
                        if place.local == LocalIdx::from_usize(0) {
                            statement.kind = StatementKind::Assign(
                                Place::new(LocalIdx::from_usize(0)),
                                Rvalue::Use(Operand::Constant(MirConst {
                                    kind: MirConstKind::Int(999_999),
                                    ty: generator.i32_ty,
                                    span: Span::DUMMY,
                                })),
                            );
                        }
                    }
                }
            }
        }
        match validate_pair(&ctx, &before, &after) {
            TvVerdict::Violation(_) => {}
            other => panic!("expected a violation, got {other:?}"),
        }
    }
}
