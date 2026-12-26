//! Targeted fixtures for `lower_dyn_fatten` / `lower_dyn_fatten_operand`.
//!
//! Each fixture builds a minimal `dyn Trait` / `Box<dyn Trait>` `TyCtx` with a
//! registered impl and asserts the exact MIR shape (vtable constant, tuple
//! aggregate, data ref) so mutations that delete a guard or arm fail.

use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::def_id::{AdtId, FnDefId, TraitDefId};
use glyim_core::primitives::{Abi, Mutability, Safety};
use glyim_mir::{AggregateKind, MirConstKind, Rvalue, StatementKind, TerminatorKind};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, PatternKind};

const BOX_ADT: usize = 1040;

struct DynFixture {
    ctx: TyCtx,
    box_dyn_ty: Ty,
    ref_dyn_ty: Ty,
    concrete_ty: Ty,
    other_ty: Ty,
    box_new_id: FnDefId,
    interner: glyim_core::interner::Interner,
}

fn dyn_ty(ctx: &mut TyCtxMut, trait_id: TraitDefId) -> Ty {
    let trait_ref = TraitRef {
        def_id: trait_id,
        substs: Substitution::empty(),
    };
    let pred = Predicate::Trait(TraitPredicate {
        trait_ref,
        polarity: ImplPolarity::Positive,
    });
    let binder = Binder::bind(vec![pred].into_boxed_slice(), vec![].into_boxed_slice());
    ctx.mk_ty(TyKind::Dynamic(binder, Region::Erased))
}

fn build_fixture(implemented: bool) -> DynFixture {
    let mut ctx_mut = test_ty_ctx();
    let trait_id = TraitDefId::from_usize(3001);
    let trait_name = ctx_mut.resolver().intern("Speak");
    ctx_mut.register_trait_def(
        trait_id,
        TraitDef {
            name: trait_name,
            methods: vec![],
            associated_types: vec![],
        },
    );

    let dyn_ty = dyn_ty(&mut ctx_mut, trait_id);
    let box_substs = ctx_mut.intern_substitution(vec![GenericArg::Ty(dyn_ty)]);
    let box_dyn_ty = ctx_mut.mk_ty(TyKind::Adt(AdtId::from_usize(BOX_ADT), box_substs));
    let ref_dyn_ty = ctx_mut.mk_ref(
        Region::Erased,
        dyn_ty,
        glyim_core::primitives::Mutability::Not,
    );

    // A concrete struct ADT that implements Speak.
    let concrete_adt = AdtId::from_usize(5001);
    let concrete_ty = ctx_mut.mk_ty(TyKind::Adt(concrete_adt, Substitution::empty()));
    let other_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
    if implemented {
        let mname = ctx_mut.resolver().intern("speak");
        ctx_mut.register_impl_method(trait_id, concrete_ty, mname, FnDefId::from_usize(7001));
    }

    // Register a synthetic `Box::new` builtin method (AdtId 1040, name "new").
    let box_new_id = FnDefId::from_usize(4242);
    let new_name = ctx_mut.resolver().intern("new");
    let sig = FnSig {
        inputs: ctx_mut.intern_substitution(vec![GenericArg::Ty(concrete_ty)]),
        output: box_dyn_ty,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    ctx_mut
        .builtin_method_fns
        .insert((AdtId::from_usize(BOX_ADT), new_name), (box_new_id, sig));

    // A callee `take(d: Box<dyn Speak>)` for argument-position fattening.
    let callee = FnDefId::from_usize(8001);
    let sig = FnSig {
        inputs: ctx_mut.intern_substitution(vec![GenericArg::Ty(box_dyn_ty)]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    ctx_mut.register_fn_sig(callee, sig);

    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();
    DynFixture {
        ctx,
        box_dyn_ty,
        ref_dyn_ty,
        concrete_ty,
        other_ty,
        box_new_id,
        interner,
    }
}

fn box_new_call(f: &DynFixture, arg: thir::Expr) -> thir::Expr {
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let fn_ty = f.ctx.mk_ty(TyKind::FnDef(
        f.box_new_id,
        f.ctx
            .intern_substitution(vec![GenericArg::Ty(f.concrete_ty)]),
    ));
    let func = b.expr(ExprKind::FnRef(f.box_new_id), fn_ty);
    b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![arg],
        },
        f.box_dyn_ty,
    )
}

fn let_init_body(f: &DynFixture, ty: Ty, init: thir::Expr) -> thir::Body {
    let b = ThirBuilder::new(ty, f.interner.clone());
    let name = b.make_name("d");
    let pat = b.pat(
        PatternKind::Binding {
            var_id: thir::LocalVarId::from_usize(0),
            name,
            mutability: Mutability::Not,
            binding_ty: None,
            subpattern: None,
        },
        ty,
    );
    b.into_body(
        vec![thir::Stmt::Let {
            name,
            ty,
            pat,
            init: Some(init),
            span: Span::DUMMY,
        }],
        vec![],
    )
}

fn ret_init_body(f: &DynFixture, ret_ty: Ty, init: thir::Expr) -> thir::Body {
    let b = ThirBuilder::new(ret_ty, f.interner.clone());
    b.into_body(
        vec![thir::Stmt::Return {
            value: Some(init),
            span: Span::DUMMY,
        }],
        vec![],
    )
}

fn has_vtable(result: &crate::lower::LowerResult) -> bool {
    result.body.basic_blocks.iter().any(|bb| {
        bb.statements.iter().any(|s| {
            if let StatementKind::Assign(_, rv) = &s.kind {
                match rv {
                    Rvalue::Aggregate(AggregateKind::Tuple, ops) => ops.iter().any(|op| {
                        matches!(
                            op,
                            glyim_mir::Operand::Constant(c)
                                if matches!(c.kind, MirConstKind::VTable { .. })
                        )
                    }),
                    Rvalue::Use(glyim_mir::Operand::Constant(c)) => {
                        matches!(c.kind, MirConstKind::VTable { .. })
                    }
                    _ => false,
                }
            } else {
                false
            }
        })
    })
}

fn has_box_new_call(result: &crate::lower::LowerResult) -> bool {
    result.body.basic_blocks.iter().any(|bb| {
        if let TerminatorKind::Call { func, .. } = &bb.terminator.kind {
            matches!(
                func,
                glyim_mir::Operand::Constant(c)
                    if matches!(c.kind, MirConstKind::Fn(id, _) if id.to_raw() == 4242)
            )
        } else {
            false
        }
    })
}

// ---- dyn_trait_id (Dynamic / Box / Ref / other arms) ----

#[test]
fn fatten_box_dyn_from_box_new_succeeds() {
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let init = b.expr(
        ExprKind::Literal(thir::Literal::Int(1, None)),
        f.concrete_ty,
    );
    let call = box_new_call(&f, init);
    let body = let_init_body(&f, f.box_dyn_ty, call);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    assert!(
        has_vtable(&result),
        "Box<dyn T> from Box::new(concrete) must emit a VTable aggregate"
    );
    assert!(
        !has_box_new_call(&result),
        "the Box::new call must be bypassed by fattening"
    );
}

#[test]
fn fatten_box_dyn_from_box_call_mismatched_arg_count_is_not_fattened() {
    // A 2-arg call is not `Box::new`; anything else that looks like a dyn
    // init must fall through the ordinary path.
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let arg = b.expr(
        ExprKind::Literal(thir::Literal::Int(1, None)),
        f.concrete_ty,
    );
    let fn_ty = f
        .ctx
        .mk_ty(TyKind::FnDef(f.box_new_id, Substitution::empty()));
    let func = b.expr(ExprKind::FnRef(f.box_new_id), fn_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![arg.clone(), arg],
        },
        f.box_dyn_ty,
    );
    let body = let_init_body(&f, f.box_dyn_ty, call);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        !has_vtable(&result),
        "multi-arg Box-like call, even if init is dyn-typed, must not fatten"
    );
}

#[test]
fn fatten_box_dyn_of_already_dyn_init_is_a_move() {
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let var = b.expr(ExprKind::Err, f.box_dyn_ty);
    let body = let_init_body(&f, f.box_dyn_ty, var);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        !has_vtable(&result),
        "initializing Box<dyn T> from a dyn value is a plain move"
    );
}

#[test]
fn fatten_box_dyn_from_concrete_box_value_projects_field_zero() {
    let f = build_fixture(true);
    // Build a `Box<Concrete>` type (Adt 1040 with concrete arg).
    let box_concrete = f.ctx.mk_ty(TyKind::Adt(
        AdtId::from_usize(BOX_ADT),
        f.ctx
            .intern_substitution(vec![GenericArg::Ty(f.concrete_ty)]),
    ));
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let var = b.expr(ExprKind::Err, box_concrete);
    let body = let_init_body(&f, f.box_dyn_ty, var);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        has_vtable(&result),
        "Box<Concrete> value must fatten to Box<dyn Trait>"
    );
    let has_field_zero = result.body.basic_blocks.iter().any(|bb| {
        bb.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Ref(place, _)) => place
                .projection
                .iter()
                .any(|p| matches!(p, glyim_mir::ProjectionElem::Field(idx) if idx.index() == 0)),
            _ => false,
        })
    });
    assert!(
        has_field_zero,
        "Box<Concrete> data ref must project Field(0).Deref"
    );
}

#[test]
fn fatten_box_dyn_from_plain_concrete_place_is_rejected() {
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let var = b.expr(ExprKind::Err, f.concrete_ty);
    let body = let_init_body(&f, f.box_dyn_ty, var);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        !has_vtable(&result),
        "a bare concrete place cannot initialize Box<dyn T>"
    );
}

#[test]
fn fatten_ref_dyn_from_ref_expr_succeeds() {
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.ref_dyn_ty, f.interner.clone());
    let inner = b.expr(
        ExprKind::Literal(thir::Literal::Int(1, None)),
        f.concrete_ty,
    );
    let r = b.expr(
        ExprKind::Ref {
            mutability: Mutability::Not,
            operand: Box::new(inner),
        },
        f.ref_dyn_ty,
    );
    let body = let_init_body(&f, f.ref_dyn_ty, r);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    assert!(
        has_vtable(&result),
        "&dyn T from &Concrete must materialize the fat pair"
    );
    // The RefDyn destination is returned as a Ref to a temp, not the bare
    // tuple aggregate.
    let has_ref_to_fat = result.body.basic_blocks.iter().any(|bb| {
        bb.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(place, Rvalue::Ref(src, _))
                    if place.local != src.local
            )
        })
    });
    assert!(
        has_ref_to_fat,
        "&dyn T destination must return Ref(fat_temp)"
    );
}

#[test]
fn fatten_ref_dyn_from_concrete_place_succeeds() {
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.ref_dyn_ty, f.interner.clone());
    let inner = b.expr(ExprKind::Err, f.concrete_ty);
    let body = let_init_body(&f, f.ref_dyn_ty, inner);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        has_vtable(&result),
        "&dyn T from a concrete place must materialize the fat pair"
    );
}

#[test]
fn fatten_returns_none_for_non_dyn_destination() {
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.other_ty, f.interner.clone());
    let inner = b.expr(ExprKind::Err, f.concrete_ty);
    let body = let_init_body(&f, f.other_ty, inner);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(!has_vtable(&result), "non-dyn destination must not fatten");
}

#[test]
fn fatten_returns_none_when_concrete_does_not_implement_trait() {
    let f = build_fixture(false);
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let fn_ty = f.ctx.mk_ty(TyKind::FnDef(
        f.box_new_id,
        f.ctx
            .intern_substitution(vec![GenericArg::Ty(f.concrete_ty)]),
    ));
    let func = b.expr(ExprKind::FnRef(f.box_new_id), fn_ty);
    let arg = b.expr(ExprKind::Err, f.concrete_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![arg],
        },
        f.box_dyn_ty,
    );
    let body = let_init_body(&f, f.box_dyn_ty, call);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        !has_vtable(&result),
        "a concrete type without the trait impl must not fatten"
    );
}

#[test]
fn fatten_box_dyn_from_ref_expr_with_box_dest_is_none() {
    // `is_ref_dest` is false for Box<dyn T>: a `&Concrete` init does not
    // qualify as the Box::new argument path.
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let inner = b.expr(ExprKind::Err, f.concrete_ty);
    let r = b.expr(
        ExprKind::Ref {
            mutability: Mutability::Not,
            operand: Box::new(inner),
        },
        f.ref_dyn_ty,
    );
    let body = let_init_body(&f, f.box_dyn_ty, r);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        !has_vtable(&result),
        "Box<dyn T> destination must not accept a bare &Concrete ref form"
    );
}

#[test]
fn fatten_return_position_box_dyn_works() {
    let f = build_fixture(true);
    let b = ThirBuilder::new(f.box_dyn_ty, f.interner.clone());
    let fn_ty = f.ctx.mk_ty(TyKind::FnDef(
        f.box_new_id,
        f.ctx
            .intern_substitution(vec![GenericArg::Ty(f.concrete_ty)]),
    ));
    let func = b.expr(ExprKind::FnRef(f.box_new_id), fn_ty);
    let arg = b.expr(ExprKind::Err, f.concrete_ty);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![arg],
        },
        f.box_dyn_ty,
    );
    let body = ret_init_body(&f, f.box_dyn_ty, call);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        has_vtable(&result),
        "return-position fattening must emit the vtable aggregate"
    );
}

#[test]
fn fatten_operand_in_call_argument_position() {
    let f = build_fixture(true);
    // A function `take(d: Box<dyn Speak>)`, registered by build_fixture.
    let callee = FnDefId::from_usize(8001);
    let b = ThirBuilder::new(Ty::UNIT, f.interner.clone());
    let fn_ty = f.ctx.mk_ty(TyKind::FnDef(callee, Substitution::empty()));
    let func = b.expr(ExprKind::FnRef(callee), fn_ty);
    let arg = b.expr(ExprKind::Err, f.concrete_ty);
    let box_call = box_new_call(&f, arg);
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![box_call],
        },
        Ty::UNIT,
    );
    let body = b.into_body(vec![thir::Stmt::Expr { expr: call }], vec![]);
    let mock = TestLowerCtx::new(&f.ctx);
    let result = lower_body(&mock, &body);
    assert!(
        has_vtable(&result),
        "by-value dyn call argument must be fattened via lower_dyn_fatten_operand"
    );
    assert!(
        !has_box_new_call(&result),
        "the inner Box::new call must be bypassed in argument position"
    );
}
