//! Base-type matrix for `lower_dynamic_range_slice`: slice refs, Vec,
//! String (primitive and ADT), arrays, and non-slice rejection.

use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::primitives::{IntTy, Mutability};
use glyim_mir::{Rvalue, StatementKind};
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, Literal};

fn array_ty(ctx: &mut TyCtxMut, elem: Ty, len: u64) -> Ty {
    let len_const = Const {
        kind: ConstKind::Int(i128::from(len)),
        ty: ctx.mk_ty(TyKind::Uint(glyim_core::primitives::UintTy::Usize)),
    };
    ctx.mk_ty(TyKind::Array(elem, len_const))
}

fn lower_slice_on(
    base_ty_maker: impl FnOnce(&mut TyCtxMut, Ty) -> (Ty, Ty),
    start: Option<i128>,
    end: Option<i128>,
    inclusive: bool,
) -> crate::lower::LowerResult {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let (base_ty, result_ty) = base_ty_maker(&mut m, i32_ty);
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);

    let mut b = ThirBuilder::new(result_ty, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("arr", base_ty, None, &mut stmts);
    let usize_ty = Ty::USIZE;
    let mk_bound = |n: i128| b.expr(ExprKind::Literal(Literal::Int(n, None)), usize_ty);
    let range = b.expr(
        ExprKind::Range {
            start: start.map(|n| Box::new(mk_bound(n))),
            end: end.map(|n| Box::new(mk_bound(n))),
            inclusive,
        },
        result_ty,
    );
    let idx = b.expr(
        ExprKind::Index {
            base: Box::new(b.var_ref_expr("arr", base_ty)),
            index: Box::new(range),
        },
        result_ty,
    );
    stmts.push(thir::Stmt::Expr { expr: idx });
    let body = b.into_body(stmts, vec![]);
    lower_body(&mock, &body)
}

fn has_len_with_deref(r: &crate::lower::LowerResult) -> bool {
    r.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Len(place)) => place
                .projection
                .iter()
                .any(|p| matches!(p, glyim_mir::ProjectionElem::Deref)),
            _ => false,
        })
    })
}

#[test]
fn ref_slice_base_autoderefs_before_len() {
    let result = lower_slice_on(
        |m, i32_ty| {
            let slice = m.mk_ty(TyKind::Slice(i32_ty));
            let ref_slice = m.mk_ref(Region::Erased, slice, Mutability::Not);
            (ref_slice, slice)
        },
        Some(1),
        Some(3),
        false,
    );
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    assert!(
        has_len_with_deref(&result),
        "&[T] base must be deref'd before Len"
    );
}

#[test]
fn vec_base_extracts_elem_ty_from_subst_and_derefs() {
    let result = lower_slice_on(
        |m, i32_ty| {
            let sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
            let vec_ty = m.mk_ty(TyKind::Adt(
                glyim_core::def_id::AdtId::from_usize(1020),
                sub,
            ));
            let slice = m.mk_ty(TyKind::Slice(i32_ty));
            (vec_ty, slice)
        },
        Some(1),
        None,
        false,
    );
    assert!(
        result.diagnostics.is_empty(),
        "Vec<T> range slice must extract T from substs: {:?}",
        result.diagnostics
    );
    assert!(
        has_len_with_deref(&result),
        "Vec base must deref before Len"
    );
}

#[test]
fn string_primitive_base_slices_by_u8() {
    let result = lower_slice_on(
        |m, i32_ty| {
            let s = m.mk_ty(TyKind::String);
            let slice = m.mk_ty(TyKind::Slice(i32_ty));
            (s, slice)
        },
        Some(1),
        Some(2),
        false,
    );
    assert!(
        result.diagnostics.is_empty(),
        "String primitive must slice without diagnostics: {:?}",
        result.diagnostics
    );
}

#[test]
fn string_adt_base_slices_by_u8() {
    let result = lower_slice_on(
        |m, i32_ty| {
            let s = m.mk_ty(TyKind::Adt(
                glyim_core::def_id::AdtId::from_usize(1050),
                Substitution::empty(),
            ));
            let slice = m.mk_ty(TyKind::Slice(i32_ty));
            (s, slice)
        },
        Some(1),
        Some(2),
        false,
    );
    assert!(
        result.diagnostics.is_empty(),
        "String ADT(1050) must slice without diagnostics: {:?}",
        result.diagnostics
    );
}

#[test]
fn array_base_slices_without_diagnostics() {
    let result = lower_slice_on(
        |m, i32_ty| {
            let arr = array_ty(m, i32_ty, 5);
            let slice = m.mk_ty(TyKind::Slice(i32_ty));
            (arr, slice)
        },
        Some(1),
        Some(3),
        false,
    );
    assert!(result.diagnostics.is_empty());
}

#[test]
fn non_slice_base_emits_type_error() {
    let result = lower_slice_on(
        |m, i32_ty| {
            let scalar = m.mk_ty(TyKind::Int(IntTy::I32));
            let slice = m.mk_ty(TyKind::Slice(i32_ty));
            (scalar, slice)
        },
        None,
        None,
        false,
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("dynamic range slicing requires")),
        "a non-slice base must be diagnosed, got {:?}",
        result.diagnostics
    );
}

#[test]
fn inclusive_slice_uses_max_minus_one_overflow_guard() {
    let result = lower_slice_on(
        |m, i32_ty| {
            let arr = array_ty(m, i32_ty, 5);
            let slice = m.mk_ty(TyKind::Slice(i32_ty));
            (arr, slice)
        },
        Some(1),
        Some(3),
        true,
    );
    assert!(result.diagnostics.is_empty());
    let has_guard = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::BinaryOp(_, ops)) => ops.iter().any(|op| {
                matches!(
                    op,
                    glyim_mir::Operand::Constant(c)
                        if matches!(c.kind, glyim_mir::MirConstKind::Uint(n) if n == (usize::MAX as u128 - 1))
                )
            }),
            _ => false,
        })
    });
    assert!(
        has_guard,
        "inclusive end must compare against usize::MAX - 1"
    );
}

#[test]
fn slice_pattern_length_test_counts_prefix_plus_suffix() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let scrut = b.expr(ExprKind::Literal(Literal::Unit), slice_ty);
    let elem_pat = |id: usize, name: &str| glyim_typeck::thir::Pattern {
        kind: glyim_typeck::thir::PatternKind::Binding {
            var_id: glyim_typeck::thir::LocalVarId::from_usize(id),
            name: ctx.resolver().intern(name),
            mutability: Mutability::Not,
            binding_ty: None,
            subpattern: None,
        },
        ty: i32_ty,
        span: glyim_span::Span::DUMMY,
    };
    let arms = vec![
        glyim_typeck::thir::MatchArm {
            pat: glyim_typeck::thir::Pattern {
                kind: glyim_typeck::thir::PatternKind::Slice {
                    prefix: vec![elem_pat(1, "a")],
                    slice: None,
                    suffix: vec![elem_pat(2, "b")],
                },
                ty: slice_ty,
                span: glyim_span::Span::DUMMY,
            },
            guard: None,
            body: b.expr(ExprKind::Literal(Literal::Unit), Ty::UNIT),
        },
        glyim_typeck::thir::MatchArm {
            pat: glyim_typeck::thir::Pattern::wild(slice_ty, glyim_span::Span::DUMMY),
            guard: None,
            body: b.expr(ExprKind::Literal(Literal::Unit), Ty::UNIT),
        },
    ];
    let m_expr = b.expr(
        ExprKind::Match {
            scrutinee: Box::new(scrut),
            arms,
        },
        Ty::UNIT,
    );
    let body = ThirBuilder::new(Ty::UNIT, ctx.resolver().clone()).into_body(
        vec![glyim_typeck::thir::Stmt::Expr { expr: m_expr }],
        vec![],
    );
    let result = lower_body(&mock, &body);
    let has_len_two = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(
                _,
                Rvalue::BinaryOp(
                    _,
                    [
                        a,
                        glyim_mir::Operand::Constant(c),
                    ],
                ),
            ) => {
                matches!(c.kind, glyim_mir::MirConstKind::Uint(2))
                    || matches!(a, glyim_mir::Operand::Constant(ac) if matches!(ac.kind, glyim_mir::MirConstKind::Uint(2)))
            }
            _ => false,
        })
    });
    assert!(
        has_len_two,
        "slice pattern length test must compare against prefix + suffix (2)"
    );
}
