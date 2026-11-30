//! Reference-oracle bench (plan §6 M4.11 / §5.3 CO-10).
//!
//! Dependency-free (`harness = false`), mirroring the `layout_parity`
//! bench: pins the cost of one differential pass — production
//! `check_borrows` vs the Datalog-style [`ReferenceBorrowck`] core —
//! over a fixed corpus of single-block and multi-block borrow bodies.
//! The oracle is deliberately quadratic (full-sweep fixpoints over plain
//! grids), so the pinned budget is a *watch*, not a gate: a sudden jump
//! means the corpus grew or the fixpoints stopped converging early.
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-borrowck --bench reference_oracle
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_borrowck::{BorrowckCtx, check_borrows, oracle::ReferenceBorrowck};
use glyim_core::arena::IndexVec;
use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_core::primitives::Mutability;
use glyim_mir::{
    BasicBlockData, BasicBlockIdx, Body, BorrowKind, LocalDecl, LocalIdx, Operand, Place, Rvalue,
    SourceInfo, Statement, StatementKind, Terminator, TerminatorKind,
};
use glyim_span::Span;
use glyim_type::Ty;

/// A minimal [`BorrowckCtx`] over a body (types stand in; the conflict
/// core never consults them beyond the context handle).
struct BenchCtx {
    body: Body,
    ty_ctx: glyim_type::TyCtx,
}

impl BenchCtx {
    fn new(body: &Body) -> Self {
        let ctx_mut = glyim_type::TyCtxMut::new(glyim_core::Interner::default());
        Self {
            body: body.clone(),
            ty_ctx: ctx_mut.freeze(),
        }
    }
}

impl BorrowckCtx for BenchCtx {
    fn ty_ctx(&self) -> &glyim_type::TyCtx {
        &self.ty_ctx
    }
    fn local_decl(&self, local: LocalIdx) -> &LocalDecl {
        &self.body.locals[local]
    }
    fn local_name(&self, local: LocalIdx) -> String {
        format!("_{}", local.to_raw())
    }
}

fn owned_decl() -> LocalDecl {
    LocalDecl {
        ty: Ty::UNIT,
        mutability: Mutability::Not,
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn body_from(blocks: Vec<Vec<StatementKind>>) -> Body {
    let def_id = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0));
    let mut body = Body::dummy(def_id);
    for _ in 0..5 {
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
            block.statements = statements
                .into_iter()
                .map(|kind| Statement {
                    kind,
                    source_info: SourceInfo::new(Span::DUMMY),
                })
                .collect();
            block
        })
        .collect();
    body.basic_blocks = IndexVec::from_vec(built);
    body
}

fn place(local: usize) -> Place {
    Place::new(LocalIdx::from_usize(local))
}

fn borrow(dest: usize, of: usize, kind: BorrowKind) -> StatementKind {
    StatementKind::Assign(place(dest), Rvalue::Ref(place(of), kind))
}

fn copy_use(dest: usize, src: usize) -> StatementKind {
    StatementKind::Assign(place(dest), Rvalue::Use(Operand::Copy(place(src))))
}

fn shared() -> BorrowKind {
    BorrowKind::Shared
}

fn mutable(two_phase: bool) -> BorrowKind {
    BorrowKind::Mut {
        allow_two_phase_borrow: two_phase,
    }
}

/// The differential corpus: statement-shape families of increasing loan
/// density, single- and two-block.
fn corpus() -> Vec<Body> {
    let mut bodies = Vec::new();
    for loan_count in 1..=4usize {
        // Interleaved borrows and uses of the borrowed place.
        let mut stmts = Vec::new();
        for i in 0..loan_count {
            let dest = 1 + (i % 2);
            stmts.push(borrow(
                dest,
                0,
                if i % 2 == 0 { shared() } else { mutable(false) },
            ));
            stmts.push(copy_use(3, dest));
            stmts.push(copy_use(4, 0));
        }
        bodies.push(body_from(vec![stmts]));
        // Two-block: loans in bb0, uses in bb1 (cross-block activity).
        let first: Vec<StatementKind> = (0..loan_count)
            .map(|i| {
                borrow(
                    1 + (i % 2),
                    0,
                    if i % 2 == 0 { shared() } else { mutable(true) },
                )
            })
            .collect();
        let second: Vec<StatementKind> = (0..loan_count)
            .map(|i| copy_use(3 + (i % 2), if i % 2 == 0 { 0 } else { 1 }))
            .collect();
        bodies.push(body_from(vec![first, second]));
    }
    bodies
}

fn main() {
    let bodies = corpus();

    let mut production_total = 0usize;
    let start = Instant::now();
    for body in &bodies {
        let ctx = BenchCtx::new(body);
        production_total += check_borrows(&ctx, body).errors.len();
    }
    let production = start.elapsed();

    let mut reference_total = 0usize;
    let start = Instant::now();
    for body in &bodies {
        reference_total += ReferenceBorrowck::new(body).conflict_count();
    }
    let reference = start.elapsed();

    println!("reference-oracle bench (plan M4.11 / CO-10)");
    println!("  bodies: {}", bodies.len());
    println!("  production check_borrows: {production:?} ({production_total} errors)");
    println!("  reference Datalog core:   {reference:?} ({reference_total} errors)");
    assert_eq!(
        production_total, reference_total,
        "the bench corpus must agree between the two faces"
    );
    black_box((production, reference));
}
