//! `break <value>` lowering: loop values are accepted, while/for values are
//! diagnosed as GAP-0007 class a.

use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::primitives::IntTy;
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, Literal};

#[test]
fn while_break_with_nonunit_value_is_diagnosed() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let bool_ty = m.bool_ty();
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let cond = b.expr(ExprKind::Literal(Literal::Bool(true)), bool_ty);
    let val = b.expr(ExprKind::Literal(Literal::Int(5, None)), i32_ty);
    let br = b.expr(
        ExprKind::Break {
            value: Some(Box::new(val)),
        },
        Ty::NEVER,
    );
    let body_block = b.expr(
        ExprKind::Block {
            stmts: vec![thir::Stmt::Expr { expr: br }],
            tail: None,
        },
        Ty::UNIT,
    );
    let w = b.expr(
        ExprKind::While {
            cond: Box::new(cond),
            body: Box::new(body_block),
        },
        Ty::UNIT,
    );
    let body = b.into_body(vec![thir::Stmt::Expr { expr: w }], vec![]);
    let result = lower_body(&mock, &body);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("break with a value")),
        "expected a break-value diagnostic, got {:?}",
        result.diagnostics
    );
}

#[test]
fn while_break_with_unit_value_is_clean() {
    let m = test_ty_ctx();
    let bool_ty = m.bool_ty();
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let cond = b.expr(ExprKind::Literal(Literal::Bool(true)), bool_ty);
    let val = b.expr(ExprKind::Literal(Literal::Unit), Ty::UNIT);
    let br = b.expr(
        ExprKind::Break {
            value: Some(Box::new(val)),
        },
        Ty::NEVER,
    );
    let body_block = b.expr(
        ExprKind::Block {
            stmts: vec![thir::Stmt::Expr { expr: br }],
            tail: None,
        },
        Ty::UNIT,
    );
    let w = b.expr(
        ExprKind::While {
            cond: Box::new(cond),
            body: Box::new(body_block),
        },
        Ty::UNIT,
    );
    let body = b.into_body(vec![thir::Stmt::Expr { expr: w }], vec![]);
    let result = lower_body(&mock, &body);
    assert!(
        result.diagnostics.is_empty(),
        "unit break value in while must be accepted, got {:?}",
        result.diagnostics
    );
}

#[test]
fn loop_break_with_value_is_clean_and_stored() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let val = b.expr(ExprKind::Literal(Literal::Int(7, None)), i32_ty);
    let br = b.expr(
        ExprKind::Break {
            value: Some(Box::new(val)),
        },
        Ty::NEVER,
    );
    let body_block = b.expr(
        ExprKind::Block {
            stmts: vec![thir::Stmt::Expr { expr: br }],
            tail: None,
        },
        Ty::UNIT,
    );
    let lp = b.expr(
        ExprKind::Loop {
            body: Box::new(body_block),
        },
        i32_ty,
    );
    let body = b.into_body(vec![thir::Stmt::Expr { expr: lp }], vec![]);
    let result = lower_body(&mock, &body);
    assert!(
        result.diagnostics.is_empty(),
        "loop break value must be clean, got {:?}",
        result.diagnostics
    );
    let stored = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            glyim_mir::StatementKind::Assign(
                _,
                glyim_mir::Rvalue::Use(glyim_mir::Operand::Constant(c)),
            ) => matches!(c.kind, glyim_mir::MirConstKind::Int(7)),
            _ => false,
        })
    });
    assert!(
        stored,
        "loop break value must be materialized into the break place"
    );
    let _ = Span::DUMMY;
}
