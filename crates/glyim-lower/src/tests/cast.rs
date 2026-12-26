use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::primitives::IntTy;
use glyim_test::{assert_mir, test_ty_ctx};
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, Literal};

#[test]
fn cast_expr_to_rvalue_cast() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(IntTy::I32));
    let i64_ty = ctx_mut.mk_ty(TyKind::Int(IntTy::I64));
    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);

    let b = ThirBuilder::new(i64_ty, interner);
    let cast_expr = b.expr(
        ExprKind::Cast {
            expr: Box::new(b.expr(ExprKind::Literal(Literal::Int(42, None)), i32_ty)),
        },
        i64_ty,
    );
    let body = b.into_body(vec![thir::Stmt::Expr { expr: cast_expr }], vec![]);
    let result = lower_body(&mock, &body);
    let _ = assert_mir(&ctx, &result.body).block_count(1);
}

// --- mutation hardening: every classified cast pair produces its CastKind ---

use glyim_core::primitives::{FloatTy, Mutability, UintTy};
use glyim_mir::{Body, Rvalue, StatementKind};

fn lower_cast(
    ctx: &TyCtx,
    return_ty: Ty,
    interner: &glyim_core::interner::Interner,
    inner_ty: Ty,
    target_ty: Ty,
) -> Body {
    let _ = return_ty;
    let b = ThirBuilder::new(target_ty, interner.clone());
    let lit = match ctx.ty_kind(inner_ty) {
        TyKind::Float(_) => {
            ExprKind::Literal(Literal::FloatBits(0x3ff0_0000_0000_0000, FloatTy::F64))
        }
        _ => ExprKind::Literal(Literal::Int(7, None)),
    };
    let inner = b.expr(lit, inner_ty);
    let cast_expr = b.expr(
        ExprKind::Cast {
            expr: Box::new(inner),
        },
        target_ty,
    );
    let body = b.into_body(
        vec![thir::Stmt::Return {
            value: Some(cast_expr),
            span: glyim_span::Span::DUMMY,
        }],
        vec![],
    );
    let mock = TestLowerCtx::new(ctx);
    lower_body(&mock, &body).body
}

fn cast_kinds(body: &Body) -> Vec<glyim_mir::CastKind> {
    body.basic_blocks
        .iter()
        .flat_map(|blk| blk.statements.iter())
        .filter_map(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Cast(kind, _, _)) => Some(*kind),
            _ => None,
        })
        .collect()
}

#[test]
fn cast_kind_matrix_covers_every_classified_pair() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(IntTy::I32));
    let u32_ty = ctx_mut.mk_ty(TyKind::Uint(UintTy::U32));
    let f32_ty = ctx_mut.mk_ty(TyKind::Float(FloatTy::F32));
    let f64_ty = ctx_mut.mk_ty(TyKind::Float(FloatTy::F64));
    let raw_ptr_ty = ctx_mut.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
    let ref_ty = ctx_mut.mk_ref(glyim_type::Region::Erased, i32_ty, Mutability::Not);
    let ret_ty = ctx_mut.unit_ty();
    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();

    use glyim_mir::CastKind;
    let cases: Vec<(Ty, Ty, CastKind)> = vec![
        (i32_ty, u32_ty, CastKind::IntToInt),
        (u32_ty, i32_ty, CastKind::IntToInt),
        (f64_ty, i32_ty, CastKind::FloatToInt),
        (f32_ty, u32_ty, CastKind::FloatToInt),
        (i32_ty, f64_ty, CastKind::IntToFloat),
        (u32_ty, f32_ty, CastKind::IntToFloat),
        (f32_ty, f64_ty, CastKind::FloatToFloat),
        (ref_ty, raw_ptr_ty, CastKind::PtrToPtr),
        (raw_ptr_ty, ref_ty, CastKind::PtrToPtr),
        (raw_ptr_ty, raw_ptr_ty, CastKind::PtrToPtr),
    ];
    for (inner, target, expected) in cases {
        let body = lower_cast(&ctx, ret_ty, &interner, inner, target);
        let kinds = cast_kinds(&body);
        assert!(
            kinds.contains(&expected),
            "cast {inner:?} -> {target:?} must lower to {expected:?}, got {kinds:?}"
        );
    }

    // An unclassified pair falls back to a plain Use (no pointer cast).
    let body = lower_cast(&ctx, ret_ty, &interner, i32_ty, ref_ty);
    assert!(
        cast_kinds(&body).is_empty(),
        "unclassified cast must not emit a Cast rvalue"
    );
}
