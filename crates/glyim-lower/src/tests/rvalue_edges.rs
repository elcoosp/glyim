//! Additional MIR-shape fixtures for `lower_expr_to_rvalue` arms that the
//! mutation run left uncovered: short-circuit `||`, const-fn folding,
//! variant constructors, sentinel calls, casts, literals and match control.

use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::def_id::{AdtId, FnDefId, TraitDefId};
use glyim_core::primitives::{BinOp, IntTy, Mutability, UintTy};
use glyim_mir::{AggregateKind, CastKind, MirConstKind, Rvalue, StatementKind, TerminatorKind};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, Literal, PatternKind};

fn return_expr_body(
    ctx_ty: Ty,
    expr: thir::Expr,
    interner: glyim_core::interner::Interner,
) -> thir::Body {
    let b = ThirBuilder::new(ctx_ty, interner);
    b.into_body(
        vec![thir::Stmt::Return {
            value: Some(expr),
            span: Span::DUMMY,
        }],
        vec![],
    )
}

fn has_const(result: &crate::lower::LowerResult, pred: impl Fn(&MirConstKind) -> bool) -> bool {
    result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, rv) => rv_const(rv, &pred),
            _ => false,
        })
    })
}

fn rv_const(rv: &Rvalue, pred: &impl Fn(&MirConstKind) -> bool) -> bool {
    match rv {
        Rvalue::Use(op)
        | Rvalue::UnaryOp(_, op)
        | Rvalue::Cast(_, op, _)
        | Rvalue::Repeat(op, _) => {
            matches!(op, glyim_mir::Operand::Constant(c) if pred(&c.kind))
        }
        Rvalue::BinaryOp(_, ops) => ops
            .iter()
            .any(|o| matches!(o, glyim_mir::Operand::Constant(c) if pred(&c.kind))),
        Rvalue::Aggregate(_, ops) => ops
            .iter()
            .any(|o| matches!(o, glyim_mir::Operand::Constant(c) if pred(&c.kind))),
        _ => false,
    }
}

#[test]
fn short_circuit_or_writes_true_in_short_block() {
    let m = test_ty_ctx();
    let bool_ty = m.bool_ty();
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(bool_ty, interner);
    let lhs = b.expr(ExprKind::Literal(Literal::Bool(true)), bool_ty);
    let rhs = b.expr(ExprKind::Literal(Literal::Bool(false)), bool_ty);
    let disj = b.expr(
        ExprKind::Binary {
            op: BinOp::Or,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
        bool_ty,
    );
    let body = return_expr_body(bool_ty, disj, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let true_short = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Use(glyim_mir::Operand::Constant(c)))
                    if matches!(c.kind, MirConstKind::Bool(true))
            )
        })
    });
    assert!(
        true_short,
        "|| must short-circuit to Bool(true), not Bool(false)"
    );
}

#[test]
fn const_fold_align_of_uses_alignment_value() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let tuple_sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
    let tuple_ty = m.mk_ty(TyKind::Tuple(tuple_sub));
    let fn_id = FnDefId::from_usize(9301);
    m.const_fns.insert(fn_id, "align_of".to_string());
    let call_sub = m.intern_substitution(vec![GenericArg::Ty(tuple_ty)]);
    let fn_ty = m.mk_ty(TyKind::FnDef(fn_id, call_sub));
    let usize_ty = Ty::USIZE;
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(usize_ty, interner);
    let func = b.expr(ExprKind::FnRef(fn_id), fn_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![],
        },
        usize_ty,
    );
    let body = return_expr_body(usize_ty, call, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    assert!(
        has_const(&result, |k| matches!(k, MirConstKind::Uint(4))),
        "align_of::<(i32,i32)>() must fold to Uint(4)"
    );
    assert!(
        !has_const(&result, |k| matches!(k, MirConstKind::Uint(8))),
        "align_of must use alignment, not size"
    );
}

#[test]
fn const_fold_size_of_uses_size_value() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let tuple_sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
    let tuple_ty = m.mk_ty(TyKind::Tuple(tuple_sub));
    let fn_id = FnDefId::from_usize(9302);
    m.const_fns.insert(fn_id, "size_of".to_string());
    let call_sub = m.intern_substitution(vec![GenericArg::Ty(tuple_ty)]);
    let fn_ty = m.mk_ty(TyKind::FnDef(fn_id, call_sub));
    let usize_ty = Ty::USIZE;
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(usize_ty, interner);
    let func = b.expr(ExprKind::FnRef(fn_id), fn_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![],
        },
        usize_ty,
    );
    let body = return_expr_body(usize_ty, call, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    assert!(has_const(&result, |k| matches!(k, MirConstKind::Uint(8))));
}

#[test]
fn const_fold_needs_drop_returns_bool_for_owning_type() {
    let mut m = test_ty_ctx();
    let name = m.resolver().intern("T");
    let param_ty = m.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let fn_id = FnDefId::from_usize(9303);
    m.const_fns.insert(fn_id, "needs_drop".to_string());
    let call_sub = m.intern_substitution(vec![GenericArg::Ty(param_ty)]);
    let fn_ty = m.mk_ty(TyKind::FnDef(fn_id, call_sub));
    let bool_ty = m.bool_ty();
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(bool_ty, interner);
    let func = b.expr(ExprKind::FnRef(fn_id), fn_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![],
        },
        bool_ty,
    );
    let body = return_expr_body(bool_ty, call, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    assert!(has_const(&result, |k| matches!(k, MirConstKind::Uint(1))));
}

#[test]
fn variant_ctor_call_uses_expr_ty_substitution() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let substs = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let enum_ty = m.mk_ty(TyKind::Adt(AdtId::from_usize(1010), substs));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(enum_ty, interner);
    let ctor = b.expr(
        ExprKind::VariantCtor {
            adt_id: AdtId::from_usize(1010),
            variant_idx: glyim_core::def_id::VariantIdx::from_usize(1),
        },
        Ty::UNIT,
    );
    let arg = b.expr(ExprKind::Literal(Literal::Int(7, None)), i32_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(ctor),
            args: vec![arg],
        },
        enum_ty,
    );
    let body = return_expr_body(enum_ty, call, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let agg_substs = result.body.basic_blocks.iter().find_map(|blk| {
        blk.statements.iter().find_map(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Aggregate(AggregateKind::Adt(_, _, s), _)) => Some(*s),
            _ => None,
        })
    });
    assert_eq!(
        agg_substs,
        Some(substs),
        "variant ctor aggregate must carry the expression's substitution"
    );
}

#[test]
fn copy_sentinel_clone_returns_plain_operand() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let substs = m.intern_substitution(vec![]);
    let sentinel = FnDefId::from_usize((u32::MAX - 3) as usize);
    let fn_ty = m.mk_ty(TyKind::FnDef(sentinel, substs));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(i32_ty, interner);
    let func = b.expr(ExprKind::FnRef(sentinel), fn_ty);
    let arg = b.expr(ExprKind::Literal(Literal::Int(9, None)), i32_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![arg],
        },
        i32_ty,
    );
    let body = return_expr_body(i32_ty, call, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    assert!(
        !has_const(&result, |k| matches!(k, MirConstKind::Error)),
        "clone sentinel over a Copy i32 must be a plain operand use"
    );
    assert!(has_const(&result, |k| matches!(k, MirConstKind::Int(9))));
}

#[test]
fn non_copy_sentinel_clone_stores_error_constant() {
    let mut m = test_ty_ctx();
    let string_ty = m.mk_ty(TyKind::String);
    let substs = m.intern_substitution(vec![]);
    let sentinel = FnDefId::from_usize((u32::MAX - 3) as usize);
    let fn_ty = m.mk_ty(TyKind::FnDef(sentinel, substs));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(string_ty, interner);
    let func = b.expr(ExprKind::FnRef(sentinel), fn_ty);
    let arg = b.expr(ExprKind::Literal(Literal::Unit), string_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![arg],
        },
        string_ty,
    );
    let body = return_expr_body(string_ty, call, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    assert!(
        has_const(&result, |k| matches!(k, MirConstKind::Error)),
        "non-Copy sentinel fallback must store an Error constant"
    );
}

#[test]
fn fn_ptr_to_raw_ptr_cast_kind() {
    let mut m = test_ty_ctx();
    let sig = FnSig {
        inputs: m.intern_substitution(vec![]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: glyim_core::primitives::Safety::Safe,
        abi: glyim_core::primitives::Abi::Glyim,
    };
    let fnptr_ty = m.mk_ty(TyKind::FnPtr(sig));
    let raw_ty = m.mk_ty(TyKind::RawPtr(Ty::UNIT, Mutability::Not));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(raw_ty, interner);
    let inner = b.expr(ExprKind::Literal(Literal::Unit), fnptr_ty);
    let cast = b.expr(
        ExprKind::Cast {
            expr: Box::new(inner),
        },
        raw_ty,
    );
    let body = return_expr_body(raw_ty, cast, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let kinds: Vec<CastKind> = result
        .body
        .basic_blocks
        .iter()
        .flat_map(|blk| blk.statements.iter())
        .filter_map(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Cast(k, _, _)) => Some(*k),
            _ => None,
        })
        .collect();
    assert!(
        kinds.contains(&CastKind::FnPtrToPtr),
        "fn() -> raw pointer cast must be FnPtrToPtr, got {kinds:?}"
    );
}

#[test]
fn array_literal_takes_element_ty_from_array_type() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let len_const = Const {
        kind: ConstKind::Int(2),
        ty: Ty::USIZE,
    };
    let arr_ty = m.mk_ty(TyKind::Array(i32_ty, len_const));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(arr_ty, interner);
    let e1 = b.expr(ExprKind::Literal(Literal::Int(1, None)), i32_ty);
    let e2 = b.expr(ExprKind::Literal(Literal::Int(2, None)), i32_ty);
    let arr = b.expr(ExprKind::Array(vec![e1, e2]), arr_ty);
    let body = return_expr_body(arr_ty, arr, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let elem = result.body.basic_blocks.iter().find_map(|blk| {
        blk.statements.iter().find_map(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Aggregate(AggregateKind::Array(e), _)) => Some(*e),
            _ => None,
        })
    });
    assert_eq!(elem, Some(i32_ty));
}

#[test]
fn uint_and_char_literals_lower_to_matching_mir_consts() {
    let mut m = test_ty_ctx();
    let u32_ty = m.mk_ty(TyKind::Uint(UintTy::U32));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);

    let b = ThirBuilder::new(u32_ty, interner.clone());
    let lit = b.expr(ExprKind::Literal(Literal::Uint(7, None)), u32_ty);
    let body = return_expr_body(u32_ty, lit, interner.clone());
    let result = lower_body(&mock, &body);
    assert!(has_const(&result, |k| matches!(k, MirConstKind::Uint(7))));

    let b = ThirBuilder::new(u32_ty, interner.clone());
    let ch = b.expr(ExprKind::Literal(Literal::Char('x')), u32_ty);
    let wild = b.expr(ExprKind::Literal(Literal::Unit), u32_ty);
    let m_expr = b.expr(
        ExprKind::Match {
            scrutinee: Box::new(ch),
            arms: vec![
                thir::MatchArm {
                    pat: thir::Pattern {
                        kind: PatternKind::Literal(Literal::Char('x')),
                        ty: u32_ty,
                        span: Span::DUMMY,
                    },
                    guard: None,
                    body: wild,
                },
                thir::MatchArm {
                    pat: thir::Pattern::wild(u32_ty, Span::DUMMY),
                    guard: None,
                    body: b.expr(ExprKind::Literal(Literal::Unit), u32_ty),
                },
            ],
        },
        u32_ty,
    );
    let body = return_expr_body(u32_ty, m_expr, interner);
    let result = lower_body(&mock, &body);
    assert!(has_const(&result, |k| matches!(k, MirConstKind::Char('x'))));
}

#[test]
fn match_arm_dispatch_tries_every_literal_arm() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(i32_ty, interner);
    let scrut = b.expr(ExprKind::Literal(Literal::Int(1, None)), i32_ty);
    let arm_pat = |n: i128| thir::Pattern {
        kind: PatternKind::Literal(Literal::Int(n, None)),
        ty: i32_ty,
        span: Span::DUMMY,
    };
    let arm_body = |n: i128| b.expr(ExprKind::Literal(Literal::Int(n, None)), i32_ty);
    let arms = vec![
        thir::MatchArm {
            pat: arm_pat(1),
            guard: None,
            body: arm_body(11),
        },
        thir::MatchArm {
            pat: arm_pat(2),
            guard: None,
            body: arm_body(22),
        },
        thir::MatchArm {
            pat: thir::Pattern::wild(i32_ty, Span::DUMMY),
            guard: None,
            body: arm_body(33),
        },
    ];
    let m_expr = b.expr(
        ExprKind::Match {
            scrutinee: Box::new(scrut),
            arms,
        },
        i32_ty,
    );
    let body = return_expr_body(i32_ty, m_expr, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    // Each arm's body literal must be lowered (its value materialized).
    for n in [11, 22, 33] {
        assert!(
            has_const(&result, |k| matches!(k, MirConstKind::Int(v) if *v == n)),
            "arm body literal {n} must be lowered"
        );
    }
    let switch_count = result
        .body
        .basic_blocks
        .iter()
        .filter(|blk| matches!(blk.terminator.kind, TerminatorKind::SwitchInt { .. }))
        .count();
    assert!(
        switch_count >= 2,
        "each refutable arm must test, got {switch_count} switches"
    );
    let switch_targets: Vec<usize> = result
        .body
        .basic_blocks
        .iter()
        .filter_map(|blk| match &blk.terminator.kind {
            TerminatorKind::SwitchInt { targets, .. } => Some(targets.otherwise().index()),
            _ => None,
        })
        .collect();
    let chained = switch_targets.iter().any(|bb| {
        matches!(
            result.body.basic_blocks[glyim_mir::BasicBlockIdx::from_usize(*bb)]
                .terminator
                .kind,
            TerminatorKind::SwitchInt { .. }
        )
    });
    assert!(
        chained,
        "the first arm's true target must be the next arm's test block"
    );
}

#[test]
fn diverging_match_arm_keeps_its_return_terminator() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(i32_ty, interner);
    let scrut = b.expr(ExprKind::Literal(Literal::Int(1, None)), i32_ty);
    let ret = b.expr(
        ExprKind::Return {
            value: Some(Box::new(
                b.expr(ExprKind::Literal(Literal::Int(5, None)), i32_ty),
            )),
        },
        Ty::NEVER,
    );
    let arms = vec![thir::MatchArm {
        pat: thir::Pattern::wild(i32_ty, Span::DUMMY),
        guard: None,
        body: ret,
    }];
    let m_expr = b.expr(
        ExprKind::Match {
            scrutinee: Box::new(scrut),
            arms,
        },
        i32_ty,
    );
    let body = return_expr_body(i32_ty, m_expr, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let ret_terms = result
        .body
        .basic_blocks
        .iter()
        .filter(|blk| matches!(blk.terminator.kind, TerminatorKind::Return))
        .count();
    assert!(
        ret_terms >= 1,
        "a never-typed arm must keep its Return terminator"
    );
}

#[test]
fn tuple_field_names_resolve_to_field_index() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
    let tuple_ty = m.mk_ty(TyKind::Tuple(sub));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(i32_ty, interner);
    let recv = b.expr(ExprKind::Literal(Literal::Unit), tuple_ty);
    let name1 = ctx.resolver().intern("1");
    let field = b.expr(
        ExprKind::Field {
            receiver: Box::new(recv),
            field: name1,
            ty: i32_ty,
        },
        i32_ty,
    );
    let body = return_expr_body(i32_ty, field, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let has_field1 = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(place, rv) => {
                let lhs = place
                    .projection
                    .iter()
                    .any(|p| matches!(p, glyim_mir::ProjectionElem::Field(idx) if idx.index() == 1));
                let rhs = match rv {
                    Rvalue::Use(
                        glyim_mir::Operand::Copy(p) | glyim_mir::Operand::Move(p),
                    ) => p
                        .projection
                        .iter()
                        .any(|e| matches!(e, glyim_mir::ProjectionElem::Field(idx) if idx.index() == 1)),
                    _ => false,
                };
                lhs || rhs
            }
            _ => false,
        })
    });
    assert!(has_field1, "tuple .1 field must resolve to Field(1)");
}

#[test]
fn deref_box_reads_field_zero_then_deref() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let box_ty = m.mk_ty(TyKind::Adt(AdtId::from_usize(1040), sub));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(i32_ty, interner);
    let boxed = b.expr(ExprKind::Literal(Literal::Unit), box_ty);
    let deref = b.expr(
        ExprKind::Unary {
            op: glyim_core::primitives::UnOp::Deref,
            operand: Box::new(boxed),
        },
        i32_ty,
    );
    let body = return_expr_body(i32_ty, deref, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let has_place = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(place, rv) => {
                let ok = |p: &glyim_mir::Place| {
                    p.projection.iter().any(
                        |e| matches!(e, glyim_mir::ProjectionElem::Field(idx) if idx.index() == 0),
                    ) && p
                        .projection
                        .iter()
                        .any(|e| matches!(e, glyim_mir::ProjectionElem::Deref))
                };
                let src_ok = match rv {
                    Rvalue::Use(glyim_mir::Operand::Copy(p) | glyim_mir::Operand::Move(p)) => ok(p),
                    _ => false,
                };
                ok(place) || src_ok
            }
            _ => false,
        })
    });
    assert!(has_place, "*Box<i32> must project Field(0).Deref");
}

#[test]
fn dynamic_call_by_ref_receiver_keeps_copy_operand() {
    let mut m = test_ty_ctx();
    let trait_id = TraitDefId::from_usize(3301);
    let mname = m.resolver().intern("m");
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let self_ref_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Mut);
    let sig = FnSig {
        inputs: m.intern_substitution(vec![GenericArg::Ty(self_ref_ty)]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: glyim_core::primitives::Safety::Safe,
        abi: glyim_core::primitives::Abi::Glyim,
    };
    m.register_trait_def(
        trait_id,
        TraitDef {
            name: m.resolver().intern("T"),
            methods: vec![MethodDef {
                name: mname,
                sig,
                fn_def_id: None,
                has_generic_params: false,
            }],
            associated_types: vec![],
        },
    );
    let sub = m.intern_substitution(vec![]);
    let fn_ty = m.mk_ty(TyKind::FnDef(FnDefId::from_usize(1), sub));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let recv = b.expr(
        ExprKind::VarRef(thir::LocalVarId::from_usize(0)),
        self_ref_ty,
    );
    let call = b.expr(
        ExprKind::DynamicCall {
            receiver: Box::new(recv.clone()),
            trait_def_id: trait_id,
            method_name: mname,
            args: vec![recv],
            self_ty: None,
            dyn_method: None,
        },
        Ty::UNIT,
    );
    let body = return_expr_body(Ty::UNIT, call, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let arg_is_move = result.body.basic_blocks.iter().any(|blk| {
        if let TerminatorKind::Call { args, .. } = &blk.terminator.kind {
            args.iter()
                .any(|a| matches!(a, glyim_mir::Operand::Move(_)))
        } else {
            false
        }
    });
    assert!(
        !arg_is_move,
        "by-ref trait receiver must stay Copy in the call argument list"
    );
    let _ = fn_ty;
}

#[test]
fn match_ref_scrutinee_derefs_before_pattern_test() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let ref_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let scrut = b.expr(ExprKind::Literal(Literal::Unit), ref_ty);
    let m_expr = b.expr(
        ExprKind::Match {
            scrutinee: Box::new(scrut),
            arms: vec![thir::MatchArm {
                pat: thir::Pattern::wild(i32_ty, Span::DUMMY),
                guard: None,
                body: b.expr(ExprKind::Literal(Literal::Unit), Ty::UNIT),
            }],
        },
        Ty::UNIT,
    );
    let body = return_expr_body(Ty::UNIT, m_expr, ctx.resolver().clone());
    let result = lower_body(&mock, &body);
    let has_deref_copy = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Use(glyim_mir::Operand::Copy(p))) => p
                .projection
                .iter()
                .any(|e| matches!(e, glyim_mir::ProjectionElem::Deref)),
            _ => false,
        })
    });
    assert!(
        has_deref_copy,
        "match over &T must deref the scrutinee before testing"
    );
}
