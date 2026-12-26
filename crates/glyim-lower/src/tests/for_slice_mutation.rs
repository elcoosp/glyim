//! For-loop slice iteration paths: `&[T]`, bare `[T]` and `&Vec<T>` through
//! the `as_slice` builtin desugar.

use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::def_id::{AdtId, CrateId, DefId, FnDefId, LocalDefId};
use glyim_core::primitives::{Abi, IntTy, Mutability, Safety};
use glyim_mir::{MirConstKind, ProjectionElem, Rvalue, StatementKind, TerminatorKind};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, PatternKind};

fn for_body(iter_ty: Ty, elem_ty: Ty, interner: glyim_core::interner::Interner) -> thir::Body {
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let pat = b.pat(
        PatternKind::Binding {
            var_id: thir::LocalVarId::from_usize(5),
            name: b.make_name("x"),
            mutability: Mutability::Not,
            binding_ty: None,
            subpattern: None,
        },
        elem_ty,
    );
    let iterable = b.expr(ExprKind::VarRef(thir::LocalVarId::from_usize(0)), iter_ty);
    let body_expr = b.expr(ExprKind::Literal(thir::Literal::Unit), Ty::UNIT);
    let for_expr = b.expr(
        ExprKind::For {
            pat: Box::new(pat),
            iterable: Box::new(iterable),
            body: Box::new(body_expr),
            next: None,
            into_iter: None,
        },
        Ty::UNIT,
    );
    thir::Body {
        owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0)),
        params: vec![thir::Param {
            name: b.make_name("iter"),
            pat: b.pat(
                PatternKind::Binding {
                    var_id: thir::LocalVarId::from_usize(0),
                    name: b.make_name("iter"),
                    mutability: Mutability::Not,
                    binding_ty: None,
                    subpattern: None,
                },
                iter_ty,
            ),
            local: thir::LocalVarId::from_usize(0),
            ty: iter_ty,
            span: Span::DUMMY,
        }],
        stmts: vec![thir::Stmt::Expr { expr: for_expr }],
        return_ty: Ty::UNIT,
        span: Span::DUMMY,
    }
}

fn has_len(result: &crate::lower::LowerResult) -> bool {
    result.body.basic_blocks.iter().any(|blk| {
        blk.statements
            .iter()
            .any(|s| matches!(&s.kind, StatementKind::Assign(_, Rvalue::Len(_))))
    })
}

fn has_index_projection(result: &crate::lower::LowerResult) -> bool {
    result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(place, rv) => {
                place
                    .projection
                    .iter()
                    .any(|p| matches!(p, ProjectionElem::Index(_)))
                    || match rv {
                        Rvalue::Use(glyim_mir::Operand::Copy(p) | glyim_mir::Operand::Move(p)) => p
                            .projection
                            .iter()
                            .any(|e| matches!(e, ProjectionElem::Index(_))),
                        _ => false,
                    }
            }
            _ => false,
        })
    })
}

fn has_shared_ref_rvalue(result: &crate::lower::LowerResult) -> bool {
    result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Ref(_, glyim_mir::BorrowKind::Shared))
            )
        })
    })
}

fn len_has_deref(result: &crate::lower::LowerResult) -> bool {
    result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Len(place)) => place
                .projection
                .iter()
                .any(|p| matches!(p, ProjectionElem::Deref)),
            _ => false,
        })
    })
}

#[test]
fn for_over_ref_slice_uses_array_index_path() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let ref_slice_ty = m.mk_ref(Region::Erased, slice_ty, Mutability::Not);
    let elem_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let body = for_body(ref_slice_ty, elem_ty, interner);
    let result = lower_body(&mock, &body);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert!(has_len(&result), "for &[T] must compute Len");
    assert!(len_has_deref(&result), "&[T] Len must deref first");
    assert!(has_index_projection(&result), "slice walk indexes elements");
    assert!(has_shared_ref_rvalue(&result), "item must be wrapped in &T");
}

#[test]
fn for_over_bare_slice_uses_array_index_path() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let elem_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let body = for_body(slice_ty, elem_ty, interner);
    let result = lower_body(&mock, &body);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert!(has_len(&result), "bare slice must compute Len");
    assert!(has_index_projection(&result));
    assert!(has_shared_ref_rvalue(&result));
}

#[test]
fn for_over_ref_vec_calls_as_slice_builtin() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let vec_sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let vec_ty = m.mk_ty(TyKind::Adt(AdtId::from_usize(1020), vec_sub));
    let ref_vec_ty = m.mk_ref(Region::Erased, vec_ty, Mutability::Not);
    let elem_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let as_slice = FnDefId::from_usize(7777);
    let as_slice_name = m.resolver().intern("as_slice");
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let ref_slice_ty = m.mk_ref(Region::Erased, slice_ty, Mutability::Not);
    let isig = FnSig {
        inputs: m.intern_substitution(vec![GenericArg::Ty(vec_ty)]),
        output: ref_slice_ty,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    m.builtin_method_fns
        .insert((AdtId::from_usize(1020), as_slice_name), (as_slice, isig));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let body = for_body(ref_vec_ty, elem_ty, interner);
    let result = lower_body(&mock, &body);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let called_as_slice = result.body.basic_blocks.iter().any(|blk| {
        if let TerminatorKind::Call {
            func: glyim_mir::Operand::Constant(c),
            ..
        } = &blk.terminator.kind
        {
            matches!(c.kind, MirConstKind::Fn(id, _) if id == as_slice)
        } else {
            false
        }
    });
    assert!(
        called_as_slice,
        "&Vec<T> iteration must materialize &[T] via Vec::as_slice"
    );
    assert!(has_len(&result));
}
