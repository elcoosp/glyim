//! Operand lowering details: variable-reference copy/move choice and
//! signature-aware call arguments (autoref reborrow).

use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::def_id::FnDefId;
use glyim_core::primitives::{Abi, IntTy, Mutability, Safety};
use glyim_mir::{BorrowKind, Operand, Rvalue, StatementKind, TerminatorKind};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, Literal};

fn has_move_operand(r: &crate::lower::LowerResult) -> bool {
    r.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Use(Operand::Move(_))) => true,
            _ => blk
                .terminator
                .kind
                .eq_call_args_any(&|op| matches!(op, Operand::Move(_))),
        })
    })
}

trait TermExt {
    fn eq_call_args_any(&self, pred: &dyn Fn(&Operand) -> bool) -> bool;
}

impl TermExt for TerminatorKind {
    fn eq_call_args_any(&self, pred: &dyn Fn(&Operand) -> bool) -> bool {
        if let TerminatorKind::Call { args, .. } = self {
            args.iter().any(pred)
        } else {
            false
        }
    }
}

#[test]
fn ref_mut_variable_reads_as_copy_reborrow() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let ref_mut_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Mut);
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let mut b = ThirBuilder::new(ref_mut_ty, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("x", ref_mut_ty, None, &mut stmts);
    let read = b.var_ref_expr("x", ref_mut_ty);
    let body = b.into_body(
        vec![thir::Stmt::Return {
            value: Some(read),
            span: Span::DUMMY,
        }],
        vec![],
    );
    let _ = stmts;
    let result = lower_body(&mock, &body);
    assert!(
        !has_move_operand(&result),
        "reading a &mut variable as an rvalue reborrows (Copy), not Move"
    );
}

#[test]
fn noncopy_variable_read_moves() {
    let mut m = test_ty_ctx();
    let name = m.resolver().intern("T");
    let param_ty = m.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let mut b = ThirBuilder::new(param_ty, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("x", param_ty, None, &mut stmts);
    let read = b.var_ref_expr("x", param_ty);
    let mut stmts2 = stmts;
    stmts2.push(thir::Stmt::Return {
        value: Some(read),
        span: Span::DUMMY,
    });
    let body = b.into_body(stmts2, vec![]);
    let result = lower_body(&mock, &body);
    assert!(
        has_move_operand(&result),
        "reading a non-Copy variable must move it"
    );
}

#[test]
fn call_argument_autoref_mut_and_shared() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let ref_mut_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Mut);
    let ref_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let callee = FnDefId::from_usize(8002);
    let isig = FnSig {
        inputs: m.intern_substitution(vec![GenericArg::Ty(ref_mut_ty), GenericArg::Ty(ref_ty)]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    m.register_fn_sig(callee, isig);
    let empty = m.intern_substitution(vec![]);
    let fn_ty = m.mk_ty(TyKind::FnDef(callee, empty));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let mut b = ThirBuilder::new(Ty::UNIT, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("x", i32_ty, None, &mut stmts);
    b.add_let_binding("y", i32_ty, None, &mut stmts);
    let func = b.expr(ExprKind::FnRef(callee), fn_ty);
    let arg_x = b.var_ref_expr("x", i32_ty);
    let arg_y = b.var_ref_expr("y", i32_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![arg_x, arg_y],
        },
        Ty::UNIT,
    );
    stmts.push(thir::Stmt::Expr { expr: call });
    let body = b.into_body(stmts, vec![]);
    let result = lower_body(&mock, &body);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let has_mut = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Ref(_, BorrowKind::Mut { .. }))
            )
        })
    });
    let has_shared = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Ref(_, BorrowKind::Shared))
            )
        })
    });
    assert!(has_mut, "owned var arg to &mut param must autoref");
    assert!(has_shared, "owned var arg to & param must autoref");
    let _ = Literal::Unit;
}
