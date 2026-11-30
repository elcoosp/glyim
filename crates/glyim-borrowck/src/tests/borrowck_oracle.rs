//! M4.11 reference oracle — the Datalog-style borrowck core (plan §6 M4.11 / §5.3 CO-10).
//!
//! Plan acceptance line (M4.11): *"Reference oracles prototypes: Datalog
//! borrowck core, naive unifier, brute-force layout (CO-10) | `DoD`:
//! differential tests run in nightly tier."* The naive-unifier third
//! shipped in `glyim-solve` (commit `cbeed724`); this module delivers the
//! **borrowck core** third: a slow-but-obviously-correct re-derivation of
//! the loan/liveness/reservation/conflict rules that
//! [`crate::check_borrows`] implements with bitsets, RPO worklists and
//! reservation caches. The reference core (`borrowck_oracle_ref`) states
//! the same rules as flat facts over plain nested `Vec`s and recomputes
//! every fixpoint by full sweeps until nothing changes — deliberately
//! quadratic, so any disagreement with production is a semantic signal
//! rather than a shared-optimization artifact (CO-10: "readily
//! checkable").
//!
//! Differential contract (what every test below pins): for the same MIR
//! body, the production borrowck and the reference core must agree on
//! accept/reject **and** on the number of conflict errors (one error per
//! conflicting `(access, loan)` pair, exactly as `check_borrows` pushes
//! them). Move analysis is out of the oracle's scope by construction:
//! every body here reads through `Operand::Copy`, so production's move
//! pass contributes zero errors and the comparison is exactly the
//! conflict core. The nightly tier scales the case count through the
//! `GLYIM_ORACLE_CASES` environment variable (the same seed-space
//! scaling the naive unifier uses).

use crate::oracle::ReferenceBorrowck;
use glyim_core::arena::IndexVec;
use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_core::primitives::Mutability;
use glyim_mir::{
    BasicBlockData, BasicBlockIdx, Body, BorrowKind, LocalDecl, LocalIdx, MirConst, MirConstKind,
    Operand, Place, ProjectionElem, Rvalue, SourceInfo, Statement, StatementKind, Terminator,
    TerminatorKind,
};
use glyim_span::Span;
use glyim_test::with_fresh_ty_ctx;
use glyim_type::{FieldIdx, Ty};
use proptest::prelude::*;

// ---------------------------------------------------------------------------
// Body-building helpers (same idioms as `borrow_tests.rs`).
// ---------------------------------------------------------------------------

/// An owned local declaration. The conflict core never consults the type
/// (liveness, loans and conflicts are type-agnostic), so `Ty::UNKNOWN`
/// stands in for every local.
fn owned_decl() -> LocalDecl {
    LocalDecl {
        ty: Ty::UNKNOWN,
        mutability: Mutability::Not,
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

/// Build a body with `locals` declared in order and the given blocks.
fn make_body(locals: usize, blocks: Vec<Vec<Statement>>) -> Body {
    let def_id = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0));
    let mut body = Body::dummy(def_id);
    for _ in 0..locals {
        body.locals.push(owned_decl());
    }
    let count = blocks.len().max(1);
    let blocks = if blocks.is_empty() {
        vec![Vec::new()]
    } else {
        blocks
    };
    let built: Vec<BasicBlockData> = blocks
        .into_iter()
        .enumerate()
        .map(|(idx, statements)| {
            let terminator = if idx + 1 == count {
                Terminator {
                    kind: TerminatorKind::Return,
                    source_info: SourceInfo::new(Span::DUMMY),
                }
            } else {
                Terminator {
                    kind: TerminatorKind::Goto {
                        target: BasicBlockIdx::from_usize(idx + 1),
                    },
                    source_info: SourceInfo::new(Span::DUMMY),
                }
            };
            let mut block = BasicBlockData::new(terminator);
            block.statements = statements;
            block
        })
        .collect();
    // `Body::dummy` seeds one empty block; the built blocks replace it whole.
    body.basic_blocks = IndexVec::from_vec(built);
    body
}

fn borrow(dest: usize, place: Place, kind: BorrowKind) -> Statement {
    Statement {
        kind: StatementKind::Assign(
            Place::new(LocalIdx::from_usize(dest)),
            Rvalue::Ref(place, kind),
        ),
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn copy_use(dest: usize, src: usize) -> Statement {
    Statement {
        kind: StatementKind::Assign(
            Place::new(LocalIdx::from_usize(dest)),
            Rvalue::Use(Operand::Copy(Place::new(LocalIdx::from_usize(src)))),
        ),
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn write_const(dest: usize) -> Statement {
    Statement {
        kind: StatementKind::Assign(
            Place::new(LocalIdx::from_usize(dest)),
            Rvalue::Use(Operand::Constant(MirConst {
                kind: MirConstKind::Uint(0),
                ty: Ty::UNKNOWN,
                span: Span::DUMMY,
            })),
        ),
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn field_place(local: usize, field: u32) -> Place {
    Place {
        local: LocalIdx::from_usize(local),
        projection: Box::from([ProjectionElem::Field(FieldIdx::from_usize(field as usize))]),
    }
}

fn storage_dead(local: usize) -> Statement {
    Statement {
        kind: StatementKind::StorageDead(LocalIdx::from_usize(local)),
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn shared() -> BorrowKind {
    BorrowKind::Shared
}

fn mutable(two_phase: bool) -> BorrowKind {
    BorrowKind::Mut {
        allow_two_phase_borrow: two_phase,
    }
}

fn place(local: usize) -> Place {
    Place::new(LocalIdx::from_usize(local))
}

/// A `Call` terminator reading `args` into `destination`, branching to
/// `target` (the successor keeps the reference local live so the loan is
/// active at the call).
fn call_term(args: Vec<Operand>, destination: usize, target: usize) -> Terminator {
    Terminator {
        kind: TerminatorKind::Call {
            func: Operand::Constant(MirConst {
                kind: MirConstKind::Uint(0),
                ty: Ty::UNKNOWN,
                span: Span::DUMMY,
            }),
            args,
            destination: Place::new(LocalIdx::from_usize(destination)),
            target: Some(BasicBlockIdx::from_usize(target)),
            cleanup: None,
        },
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

/// A `SwitchInt` terminator reading `discr`, falling through to `otherwise`.
fn switch_term(discr: usize, otherwise: usize) -> Terminator {
    Terminator {
        kind: TerminatorKind::SwitchInt {
            discr: Operand::Copy(Place::new(LocalIdx::from_usize(discr))),
            switch_ty: Ty::UNKNOWN,
            targets: glyim_mir::SwitchTargets::new(
                Box::new([]),
                BasicBlockIdx::from_usize(otherwise),
            ),
        },
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

/// The differential assertion every case funnels through: verdict AND
/// error count must agree between production and the reference core.
fn assert_agreement(ctx: &glyim_type::TyCtx, body: &Body) {
    let bor = super::test_ctx::TestBorrowckCtx::new(ctx, body);
    let result = crate::check_borrows(&bor, body);
    let prod_ok = result.errors.is_empty();
    let prod_count = result.errors.len();
    let ref_count = ReferenceBorrowck::new(body).conflict_count();
    assert_eq!(
        prod_count, ref_count,
        "M4.11 differential divergence: production accepts={prod_ok} errors={prod_count}, reference errors={ref_count}"
    );
}

/// Build a body plus a call to [`assert_agreement`] — the palette driver.
macro_rules! differential {
    ($locals:expr, $blocks:expr) => {{
        let (ctx, ()) = with_fresh_ty_ctx(|_| ());
        let body = make_body($locals, $blocks);
        assert_agreement(&ctx, &body);
    }};
}

// ---------------------------------------------------------------------------
// The curated palette: one case per rule of the conflict core. Locals:
// 0 = `x` (the borrowed place), 1/2 = reference temps, 3+ = value temps.
// ---------------------------------------------------------------------------

/// Two live shared loans of the same place never conflict
/// (`conflicts_with_active(Shared, Shared) == false`).
#[test]
fn palette_shared_shared_is_legal() {
    differential!(
        5,
        vec![vec![
            borrow(1, place(0), shared()),
            borrow(2, place(0), shared()),
            copy_use(3, 1),
            copy_use(4, 2),
        ]]
    );
}

/// A mutable reborrow while an earlier shared loan is still live conflicts
/// exactly once (the new `&mut` against the live shared loan).
#[test]
fn palette_mut_after_live_shared_conflicts() {
    differential!(
        5,
        vec![vec![
            borrow(1, place(0), shared()),
            borrow(2, place(0), mutable(false)),
            copy_use(3, 1),
        ]]
    );
}

/// A loan whose reference local is never used again is dead and does not
/// conflict with anything (liveness-driven activity, rule "a loan is
/// active at a point iff its dest local is live").
#[test]
fn palette_dead_loan_does_not_conflict() {
    differential!(
        4,
        vec![vec![
            borrow(1, place(0), shared()),
            borrow(2, place(0), mutable(false)),
        ]]
    );
}

/// Writing to a place with a live shared loan conflicts exactly once.
#[test]
fn palette_write_to_shared_conflicts() {
    differential!(
        4,
        vec![vec![
            borrow(1, place(0), shared()),
            write_const(0),
            copy_use(3, 1),
        ]]
    );
}

/// A two-phase mutable borrow stays in reservation across the reserving
/// call: the call's shared read of the borrowed place is allowed.
#[test]
fn palette_two_phase_call_is_legal() {
    let (ctx, ()) = with_fresh_ty_ctx(|_| ());
    let mut body = make_body(
        5,
        vec![
            vec![borrow(1, place(0), mutable(true))],
            vec![copy_use(4, 1)],
        ],
    );
    body.basic_blocks[BasicBlockIdx::from_usize(0)].terminator =
        call_term(vec![Operand::Copy(place(1)), Operand::Copy(place(0))], 3, 1);
    let result = crate::check_borrows(&super::test_ctx::TestBorrowckCtx::new(&ctx, &body), &body);
    assert!(
        result.errors.is_empty(),
        "two-phase reservation must admit the reserving call"
    );
    assert_agreement(&ctx, &body);
}

/// The same call with a plain (non-two-phase) mutable borrow conflicts
/// exactly once: the terminator's shared read of `x` against the active
/// mutable loan.
#[test]
fn palette_plain_mut_call_conflicts() {
    let (ctx, ()) = with_fresh_ty_ctx(|_| ());
    let mut body = make_body(
        5,
        vec![
            vec![borrow(1, place(0), mutable(false))],
            vec![copy_use(4, 1)],
        ],
    );
    body.basic_blocks[BasicBlockIdx::from_usize(0)].terminator =
        call_term(vec![Operand::Copy(place(1)), Operand::Copy(place(0))], 3, 1);
    let result = crate::check_borrows(&super::test_ctx::TestBorrowckCtx::new(&ctx, &body), &body);
    assert_eq!(result.errors.len(), 1, "plain mut borrow must conflict");
    assert_agreement(&ctx, &body);
}

/// A loan created in one block stays active in its successor: reading the
/// borrowed place there conflicts exactly once.
#[test]
fn palette_cross_block_loan_conflicts() {
    differential!(
        4,
        vec![
            vec![borrow(1, place(0), mutable(false))],
            vec![copy_use(3, 0)],
        ]
    );
}

/// The same shape with the reference local dead in the successor does not
/// conflict (the loan never activates across the edge).
#[test]
fn palette_cross_block_dead_loan_is_legal() {
    differential!(4, vec![vec![borrow(1, place(0), mutable(false))], vec![]]);
}

/// `StorageDead` kills liveness: a dead reference local's loan cannot
/// conflict with a later mutable reborrow.
#[test]
fn palette_storage_dead_kills_loan() {
    differential!(
        4,
        vec![vec![
            borrow(1, place(0), shared()),
            copy_use(3, 1),
            storage_dead(1),
            borrow(2, place(0), mutable(false)),
        ]]
    );
}

/// A `SwitchInt` terminator reading the borrowed place against a live
/// mutable loan conflicts exactly once.
#[test]
fn palette_switch_read_conflicts() {
    let (ctx, ()) = with_fresh_ty_ctx(|_| ());
    let mut body = make_body(
        4,
        vec![
            vec![borrow(1, place(0), mutable(false))],
            vec![copy_use(3, 1)],
        ],
    );
    body.basic_blocks[BasicBlockIdx::from_usize(0)].terminator = switch_term(0, 1);
    let result = crate::check_borrows(&super::test_ctx::TestBorrowckCtx::new(&ctx, &body), &body);
    assert_eq!(result.errors.len(), 1, "switch read must conflict");
    assert_agreement(&ctx, &body);
}

/// Field projections are disjoint: a live loan of `s.f0` does not conflict
/// with a write to `s.f1`, but does with a write to `s.f0`.
#[test]
fn palette_field_disjointness() {
    {
        let (ctx, ()) = with_fresh_ty_ctx(|_| ());
        let body = make_body(
            4,
            vec![vec![
                borrow(1, field_place(0, 0), shared()),
                write_const(0), // overwrites the whole local — conflicts
                copy_use(3, 1),
            ]],
        );
        let result =
            crate::check_borrows(&super::test_ctx::TestBorrowckCtx::new(&ctx, &body), &body);
        assert_eq!(
            result.errors.len(),
            1,
            "write to the loaned local conflicts"
        );
        assert_agreement(&ctx, &body);
    }
    {
        // Both sides project: `s.f0` loaned, `s.f1` written — disjoint.
        let (ctx, ()) = with_fresh_ty_ctx(|_| ());
        let mut body = make_body(4, vec![vec![borrow(1, field_place(0, 0), shared())]]);
        body.basic_blocks[BasicBlockIdx::from_usize(0)]
            .statements
            .push(Statement {
                kind: StatementKind::Assign(
                    field_place(0, 1),
                    Rvalue::Use(Operand::Constant(MirConst {
                        kind: MirConstKind::Uint(0),
                        ty: Ty::UNKNOWN,
                        span: Span::DUMMY,
                    })),
                ),
                source_info: SourceInfo::new(Span::DUMMY),
            });
        body.basic_blocks[BasicBlockIdx::from_usize(0)]
            .statements
            .push(copy_use(3, 1)); // the loan stays live across the write
        let result =
            crate::check_borrows(&super::test_ctx::TestBorrowckCtx::new(&ctx, &body), &body);
        assert!(
            result.errors.is_empty(),
            "writes to a sibling field are disjoint from the loan"
        );
        assert_agreement(&ctx, &body);
    }
}

// ---------------------------------------------------------------------------
// Property: random borrow bodies — production and reference must agree on
// the error count for every generated body. The case count scales through
// `GLYIM_ORACLE_CASES` (default 256; the nightly tier raises it).
// ---------------------------------------------------------------------------

fn statement_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0usize..3, 0usize..5, 0usize..3).prop_map(|(dest, borrowed, kind)| Op::Borrow {
            dest,
            borrowed,
            kind,
        }),
        3 => (0usize..5, 0usize..5).prop_map(|(dest, src)| Op::CopyUse { dest, src }),
        1 => (0usize..5).prop_map(|dest| Op::WriteConst(dest)),
        1 => (0usize..5).prop_map(|local| Op::StorageDead(local)),
    ]
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Borrow {
        dest: usize,
        borrowed: usize,
        /// 0 = shared, 1 = mut, 2 = two-phase mut.
        kind: usize,
    },
    CopyUse {
        dest: usize,
        src: usize,
    },
    WriteConst(usize),
    StorageDead(usize),
}

fn materialize(ops: Vec<(bool, Op)>, second_block: bool) -> Body {
    let mut first: Vec<Statement> = Vec::new();
    let mut second: Vec<Statement> = Vec::new();
    // Locals whose storage is already dead: production flags any access to
    // them as a dead-storage error (move analysis), which is outside the
    // conflict core this oracle models — so the palette never touches them.
    // The dead set evolves in PROGRAM order: block 0's ops run to completion
    // before block 1's, whatever the strategy's list order was.
    let mut dead: Vec<usize> = Vec::new();
    let mut emit = |op: &Op| -> Option<Statement> {
        match op {
            Op::Borrow { dest, borrowed, .. } if dead.contains(dest) || dead.contains(borrowed) => {
                None
            }
            Op::CopyUse { dest, src } if dead.contains(dest) || dead.contains(src) => None,
            Op::WriteConst(dest) if dead.contains(dest) => None,
            Op::StorageDead(local) if dead.contains(local) => None,
            _ => Some(match op {
                Op::Borrow {
                    dest,
                    borrowed,
                    kind,
                } => borrow(
                    *dest,
                    place(*borrowed),
                    match kind {
                        0 => shared(),
                        1 => mutable(false),
                        _ => mutable(true),
                    },
                ),
                Op::CopyUse { dest, src } => copy_use(*dest, *src),
                Op::WriteConst(dest) => write_const(*dest),
                Op::StorageDead(local) => {
                    dead.push(*local);
                    storage_dead(*local)
                }
            }),
        }
    };
    for (_in_second, op) in ops
        .iter()
        .filter(|(in_second, _)| !*in_second || !second_block)
    {
        if let Some(stmt) = emit(op) {
            first.push(stmt);
        }
    }
    if second_block {
        for (_, op) in ops.iter().filter(|(in_second, _)| *in_second) {
            if let Some(stmt) = emit(op) {
                second.push(stmt);
            }
        }
        make_body(5, vec![first, second])
    } else {
        make_body(5, vec![first])
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(oracle_cases()))]

    /// Plan M4.11 differential: for every generated borrow body, the
    /// production conflict count equals the Datalog-style reference count.
    #[test]
    fn production_matches_reference_core(
        ops in prop::collection::vec((proptest::bool::ANY, statement_strategy()), 1..=8),
        second_block in proptest::bool::ANY,
    ) {
        let (ctx, ()) = with_fresh_ty_ctx(|_| ());
        let body = materialize(ops, second_block);
        assert_agreement(&ctx, &body);
    }
}

/// Property case count: `GLYIM_ORACLE_CASES` if set (nightly tier), else 256.
fn oracle_cases() -> u32 {
    std::env::var("GLYIM_ORACLE_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(256)
}
