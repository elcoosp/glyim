use crate::*;
use glyim_core::{CrateId, DefId, FnDefId, IndexVec, IntTy, LocalDefId, Mutability};
use glyim_mir::{
    AssertMessage, BasicBlockData, BasicBlockIdx, LocalDecl, LocalIdx, MirConst, MirConstKind,
    Operand, Place, Rvalue, SourceInfo, Statement, StatementKind, Terminator, TerminatorKind,
};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::{Ty, TyCtxMut, TyKind};

fn dummy_def_id() -> DefId {
    DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0))
}

/// Build a body whose single "real" block panics via a failing `Assert` that
/// carries a `cleanup` edge to a cleanup block. The cleanup block records that
/// it ran (by writing a sentinel into a tracking local) and then Gotos the
/// normal return block. Local layout:
///   _0: UNIT (return slot)
///   _1: i32  (tracking local: 0 = not run, 42 = cleanup ran)
fn build_unwinding_body(tcx: &mut TyCtxMut) -> Body {
    let i32_ty = tcx.mk_ty(TyKind::Int(IntTy::I32));
    let mut body = Body::dummy(dummy_def_id());
    body.locals = IndexVec::from_vec(vec![
        LocalDecl {
            ty: Ty::UNIT,
            mutability: Mutability::Mut,
            source_info: SourceInfo::new(Span::DUMMY),
        },
        LocalDecl {
            ty: i32_ty,
            mutability: Mutability::Mut,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    ]);
    body.basic_blocks = IndexVec::from_vec(vec![
        BasicBlockData {
            statements: vec![],
            terminator: Terminator {
                kind: TerminatorKind::Assert {
                    cond: Operand::Constant(MirConst {
                        kind: MirConstKind::Bool(false),
                        ty: tcx.bool_ty(),
                        span: Span::DUMMY,
                    }),
                    expected: true,
                    target: BasicBlockIdx::from_usize(2),
                    cleanup: Some(BasicBlockIdx::from_usize(1)),
                    msg: AssertMessage::BoundsCheck,
                },
                source_info: SourceInfo::new(Span::DUMMY),
            },
            is_cleanup: false,
        },
        BasicBlockData {
            statements: vec![Statement {
                kind: StatementKind::Assign(
                    Place::new(LocalIdx::from_usize(1)),
                    Rvalue::Use(Operand::Constant(MirConst {
                        kind: MirConstKind::Int(42),
                        ty: i32_ty,
                        span: Span::DUMMY,
                    })),
                ),
                source_info: SourceInfo::new(Span::DUMMY),
            }],
            terminator: Terminator {
                kind: TerminatorKind::Goto {
                    target: BasicBlockIdx::from_usize(2),
                },
                source_info: SourceInfo::new(Span::DUMMY),
            },
            is_cleanup: true,
        },
        BasicBlockData {
            statements: vec![],
            terminator: Terminator {
                kind: TerminatorKind::Return,
                source_info: SourceInfo::new(Span::DUMMY),
            },
            is_cleanup: false,
        },
    ]);
    body
}

#[test]
fn panic_without_unwind_aborts() {
    // ADR-0005 (panic = abort only, accepted 2026-12-12): a failing assert
    // aborts interpretation immediately with the panic payload — there is
    // no cleanup routing. (The former unwind-on tests were deleted with
    // the unwind machinery; see GAP-0011/M9.8.)
    let mut tcx_mut = test_ty_ctx();
    let body = build_unwinding_body(&mut tcx_mut);
    let tcx = tcx_mut.freeze();
    let mut interp = Interpreter::new(&tcx);
    let result = interp.run_body(&body);
    assert!(result.is_err(), "without unwinding, a panic must abort");
}
