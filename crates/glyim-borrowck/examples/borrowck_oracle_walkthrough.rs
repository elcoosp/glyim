//! Borrowck reference-oracle consumer walkthrough (plan M4.11, CO-10).
//!
//! Runs the same small bodies through both faces — the production
//! [`check_borrows`] (bitsets, RPO worklists, reservation caches) and the
//! Datalog-style [`ReferenceBorrowck`] core (full-sweep fixpoints over
//! plain grids) — and prints the per-body verdict table, then asserts the
//! plan-M4.11 differential ("accept/reject agreement") over the palette.
//! This is the runnable proof that the two independent derivations of
//! the borrow rules agree.
//!
//! Run with:
//!
//! ```text
//! cargo run -p glyim-borrowck --example borrowck_oracle_walkthrough
//! ```

use glyim_borrowck::oracle::ReferenceBorrowck;
use glyim_borrowck::{BorrowckCtx, check_borrows};
use glyim_core::arena::IndexVec;
use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_core::primitives::Mutability;
use glyim_mir::{
    BasicBlockData, BasicBlockIdx, Body, BorrowKind, LocalDecl, LocalIdx, Operand, Place, Rvalue,
    SourceInfo, Statement, StatementKind, Terminator, TerminatorKind,
};
use glyim_span::Span;
use glyim_test::with_fresh_ty_ctx;
use glyim_type::Ty;

/// The test [`BorrowckCtx`] (same shape as `src/tests/test_ctx.rs`).
struct WalkCtx<'a> {
    ctx: &'a glyim_type::TyCtx,
    body: &'a Body,
}

impl BorrowckCtx for WalkCtx<'_> {
    fn ty_ctx(&self) -> &glyim_type::TyCtx {
        self.ctx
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

fn place(local: usize) -> Place {
    Place::new(LocalIdx::from_usize(local))
}

fn stmt(kind: StatementKind) -> Statement {
    Statement {
        kind,
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn borrow(dest: usize, of: usize, kind: BorrowKind) -> StatementKind {
    StatementKind::Assign(place(dest), Rvalue::Ref(place(of), kind))
}

fn copy_use(dest: usize, src: usize) -> StatementKind {
    StatementKind::Assign(place(dest), Rvalue::Use(Operand::Copy(place(src))))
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
            block.statements = statements.into_iter().map(stmt).collect();
            block
        })
        .collect();
    body.basic_blocks = IndexVec::from_vec(built);
    body
}

fn shared() -> BorrowKind {
    BorrowKind::Shared
}

fn mutable(two_phase: bool) -> BorrowKind {
    BorrowKind::Mut {
        allow_two_phase_borrow: two_phase,
    }
}

fn main() {
    // (name, blocks): the palette rule shapes, one row each.
    let palette: Vec<(String, Vec<Vec<StatementKind>>)> = vec![
        (
            "shared + shared (live) is legal".to_string(),
            vec![vec![
                borrow(1, 0, shared()),
                borrow(2, 0, shared()),
                copy_use(3, 1),
                copy_use(4, 2),
            ]],
        ),
        (
            "mut reborrow of a live shared loan conflicts".to_string(),
            vec![vec![
                borrow(1, 0, shared()),
                borrow(2, 0, mutable(false)),
                copy_use(3, 1),
            ]],
        ),
        (
            "dead loan never conflicts".to_string(),
            vec![vec![borrow(1, 0, shared()), borrow(2, 0, mutable(false))]],
        ),
        (
            "write through a live shared loan conflicts".to_string(),
            vec![vec![
                borrow(1, 0, shared()),
                StatementKind::Assign(
                    place(0),
                    Rvalue::Use(Operand::Constant(glyim_mir::MirConst {
                        kind: glyim_mir::MirConstKind::Uint(0),
                        ty: Ty::UNIT,
                        span: Span::DUMMY,
                    })),
                ),
                copy_use(3, 1),
            ]],
        ),
        (
            "cross-block loan still conflicts in the successor".to_string(),
            vec![
                vec![borrow(1, 0, mutable(false))],
                // Both the borrowed place and the reference local stay live.
                vec![copy_use(3, 0), copy_use(4, 1)],
            ],
        ),
    ];

    let (ctx, ()) = with_fresh_ty_ctx(|_| ());

    println!("M4.11 borrowck reference-oracle differential (CO-10)");
    println!(
        "{:<48} {:>10} {:>10}   verdict",
        "body", "production", "reference"
    );
    println!("{}", "-".repeat(80));
    let mut disagreements = 0usize;
    for (name, blocks) in &palette {
        let body = body_from(blocks.clone());
        let bor = WalkCtx {
            ctx: &ctx,
            body: &body,
        };
        let production = check_borrows(&bor, &body).errors.len();
        let reference = ReferenceBorrowck::new(&body).conflict_count();
        let verdict = if production == reference {
            "ok"
        } else {
            "DISAGREE"
        };
        if production != reference {
            disagreements += 1;
        }
        println!("{name:<48} {production:>10} {reference:>10}   {verdict}");
    }
    println!("{}", "-".repeat(80));
    assert_eq!(
        disagreements, 0,
        "plan M4.11 DoD: production and the Datalog-style core must agree on every palette body"
    );
    println!("plan M4.11 differential: accept/reject agreement over the full palette");
}
