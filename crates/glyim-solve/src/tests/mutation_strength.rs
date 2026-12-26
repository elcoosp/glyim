use crate::InferenceTable;
use glyim_core::arena::IndexVec;
use glyim_core::def_id::{AdtId, ClosureId, FnDefId, OpaqueTyId, TraitDefId};
use glyim_core::interner::Name;
use glyim_core::primitives::{Abi, FloatTy, IntTy, Mutability, Safety, UintTy};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;

fn i32_ty(ctx: &mut TyCtxMut) -> Ty {
    ctx.mk_ty(TyKind::Int(IntTy::I32))
}

fn u32_ty(ctx: &mut TyCtxMut) -> Ty {
    ctx.mk_ty(TyKind::Uint(UintTy::U32))
}

fn bool_ty(ctx: &mut TyCtxMut) -> Ty {
    ctx.mk_ty(TyKind::Bool)
}

fn param(ctx: &mut TyCtxMut, index: u32) -> Ty {
    ctx.mk_ty(TyKind::Param(ParamTy {
        index,
        name: ctx.resolver().intern(if index == 0 { "T" } else { "U" }),
    }))
}

fn subst(ctx: &mut TyCtxMut, args: Vec<GenericArg>) -> Substitution {
    ctx.intern_substitution(args)
}

fn mk_tuple(c: &mut TyCtxMut, args: Vec<GenericArg>) -> Ty {
    let s = subst(c, args);
    c.mk_ty(TyKind::Tuple(s))
}

fn mk_adt(c: &mut TyCtxMut, id: AdtId, args: Vec<GenericArg>) -> Ty {
    let s = subst(c, args);
    c.mk_ty(TyKind::Adt(id, s))
}

fn mk_fndef(c: &mut TyCtxMut, id: FnDefId, args: Vec<GenericArg>) -> Ty {
    let s = subst(c, args);
    c.mk_ty(TyKind::FnDef(id, s))
}

fn mk_closure(c: &mut TyCtxMut, id: ClosureId, args: Vec<GenericArg>) -> Ty {
    let s = subst(c, args);
    c.mk_ty(TyKind::Closure(id, s))
}

fn mk_opaque(c: &mut TyCtxMut, id: OpaqueTyId, args: Vec<GenericArg>) -> Ty {
    let s = subst(c, args);
    c.mk_ty(TyKind::Opaque(id, s))
}

fn mk_dyn_trait(c: &mut TyCtxMut, trait_id: TraitDefId, arg: Ty, region: Region) -> Ty {
    let tp = trait_pred(c, trait_id, arg);
    make_dynamic(c, vec![Predicate::Trait(tp)], region)
}

fn mk_dyn_trait_args(
    c: &mut TyCtxMut,
    trait_id: TraitDefId,
    args: Vec<GenericArg>,
    region: Region,
) -> Ty {
    let tp = TraitPredicate {
        trait_ref: TraitRef {
            def_id: trait_id,
            substs: subst(c, args),
        },
        polarity: ImplPolarity::Positive,
    };
    make_dynamic(c, vec![Predicate::Trait(tp)], region)
}

fn mk_proj(c: &mut TyCtxMut, id: TraitDefId, name: Name, args: Vec<GenericArg>) -> Ty {
    let s = subst(c, args);
    c.mk_ty(TyKind::Projection(ProjectionTy {
        trait_ref: TraitRef {
            def_id: id,
            substs: s,
        },
        item_name: name,
    }))
}

#[track_caller]
fn ok(inf: &mut InferenceTable, ctx: &mut TyCtxMut, a: Ty, b: Ty) {
    inf.unify(ctx, a, b, Span::DUMMY)
        .unwrap_or_else(|e| panic!("expected unify({a:?}, {b:?}) ok, got {e:?}"));
}

#[track_caller]
fn err(inf: &mut InferenceTable, ctx: &mut TyCtxMut, a: Ty, b: Ty) {
    assert!(
        inf.unify(ctx, a, b, Span::DUMMY).is_err(),
        "expected unify({a:?}, {b:?}) to fail"
    );
}

fn make_dynamic(ctx: &mut TyCtxMut, preds: Vec<Predicate>, region: Region) -> Ty {
    let binder = Binder::bind(
        preds.into_boxed_slice(),
        Box::new([] as [BoundVariableKind; 0]),
    );
    ctx.mk_ty(TyKind::Dynamic(binder, region))
}

fn trait_pred(ctx: &mut TyCtxMut, trait_id: TraitDefId, arg: Ty) -> TraitPredicate {
    TraitPredicate {
        trait_ref: TraitRef {
            def_id: trait_id,
            substs: subst(ctx, vec![GenericArg::Ty(arg)]),
        },
        polarity: ImplPolarity::Positive,
    }
}

#[test]
fn infer_error_unknown_never_absorb_both_orders() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let unknown = Ty::UNKNOWN;
    let never = c.mk_ty(TyKind::Never);
    ok(&mut inf, &mut c, unknown, i32_ty);
    ok(&mut inf, &mut c, i32_ty, unknown);
    ok(&mut inf, &mut c, never, i32_ty);
    ok(&mut inf, &mut c, i32_ty, never);
    ok(&mut inf, &mut c, never, u32_ty);
}

#[test]
fn infer_param_int_float_and_param_param() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let t0 = param(&mut c, 0);
    let t1 = param(&mut c, 1);
    ok(&mut inf, &mut c, t0, t0);
    err(&mut inf, &mut c, t0, t1);
    let iv = inf.new_int_var(&mut c);
    let iv_ty = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    err(&mut inf, &mut c, t0, iv_ty);
    err(&mut inf, &mut c, iv_ty, t0);
    let fv = inf.new_float_var(&mut c);
    let fv_ty = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    err(&mut inf, &mut c, t0, fv_ty);
    err(&mut inf, &mut c, fv_ty, t0);
}

#[test]
fn infer_int_var_peer_arms_and_self_resolve() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let f64_ty = c.mk_ty(TyKind::Float(FloatTy::F64));
    let bool_ty = bool_ty(&mut c);

    // Concrete int/uint peers in both positions.
    for (peer, left) in [(i32_ty, true), (u32_ty, false)] {
        let iv = inf.new_int_var(&mut c);
        let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
        if left {
            ok(&mut inf, &mut c, it, peer);
        } else {
            ok(&mut inf, &mut c, peer, it);
        }
    }

    // Inference var peers.
    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    let iv2 = inf.new_int_var(&mut c);
    let it2 = c.mk_ty(TyKind::Infer(InferVar::Int(iv2)));
    ok(&mut inf, &mut c, it, it2);

    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    let gv = inf.new_ty_var(&mut c);
    let gt = c.mk_ty(TyKind::Infer(InferVar::Ty(gv)));
    ok(&mut inf, &mut c, it, gt);
    assert!(inf.probe_ty_var(gv).is_some());

    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    let e = super::super::tests::test_error_ty(&mut c);
    ok(&mut inf, &mut c, it, e);
    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    ok(&mut inf, &mut c, it, Ty::UNKNOWN);

    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    err(&mut inf, &mut c, it, f64_ty);
    err(&mut inf, &mut c, f64_ty, it);
    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    err(&mut inf, &mut c, it, bool_ty);

    // A general var already bound to the int var: unify must see it as the
    // same variable and leave the int var unbound (no self-cycle).
    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    let gv = inf.new_ty_var(&mut c);
    let gt = c.mk_ty(TyKind::Infer(InferVar::Ty(gv)));
    ok(&mut inf, &mut c, gt, it);
    ok(&mut inf, &mut c, it, gt);
    let frozen = c.freeze();
    let resolved = inf.resolve_ty_shallow_preserve_int(&frozen, it);
    assert_eq!(resolved, it);
}

#[test]
fn infer_float_var_peer_arms_and_self_resolve() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let f32_ty = c.mk_ty(TyKind::Float(FloatTy::F32));
    let f64_ty = c.mk_ty(TyKind::Float(FloatTy::F64));
    let bool_ty = bool_ty(&mut c);

    for (peer, left) in [(f32_ty, true), (f64_ty, false)] {
        let fv = inf.new_float_var(&mut c);
        let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
        if left {
            ok(&mut inf, &mut c, ft, peer);
        } else {
            ok(&mut inf, &mut c, peer, ft);
        }
    }

    let fv = inf.new_float_var(&mut c);
    let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    let fv2 = inf.new_float_var(&mut c);
    let ft2 = c.mk_ty(TyKind::Infer(InferVar::Float(fv2)));
    ok(&mut inf, &mut c, ft, ft2);

    let fv = inf.new_float_var(&mut c);
    let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    let gv = inf.new_ty_var(&mut c);
    let gt = c.mk_ty(TyKind::Infer(InferVar::Ty(gv)));
    ok(&mut inf, &mut c, gt, ft);
    assert!(inf.probe_ty_var(gv).is_some());

    let fv = inf.new_float_var(&mut c);
    let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    let e = super::super::tests::test_error_ty(&mut c);
    ok(&mut inf, &mut c, e, ft);
    let fv = inf.new_float_var(&mut c);
    let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    ok(&mut inf, &mut c, ft, Ty::UNKNOWN);

    let fv = inf.new_float_var(&mut c);
    let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    err(&mut inf, &mut c, ft, bool_ty);
    let fv = inf.new_float_var(&mut c);
    let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    let i32_ty = i32_ty(&mut c);
    err(&mut inf, &mut c, i32_ty, ft);

    let fv = inf.new_float_var(&mut c);
    let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
    let gv = inf.new_ty_var(&mut c);
    let gt = c.mk_ty(TyKind::Infer(InferVar::Ty(gv)));
    ok(&mut inf, &mut c, gt, ft);
    ok(&mut inf, &mut c, ft, gt);
    let frozen = c.freeze();
    assert_eq!(inf.resolve_ty_shallow_preserve_int(&frozen, ft), ft);
}

#[test]
fn infer_ty_var_kinds_and_rebind() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let t0 = param(&mut c, 0);

    // General var vs concrete, both orders.
    let v = inf.new_ty_var(&mut c);
    let vt = c.mk_ty(TyKind::Infer(InferVar::Ty(v)));
    ok(&mut inf, &mut c, vt, i32_ty);
    // Bound var rebind path: unifying again re-unifies bound value.
    ok(&mut inf, &mut c, vt, i32_ty);
    err(&mut inf, &mut c, vt, u32_ty);

    // General var vs param, both orders.
    let v = inf.new_ty_var(&mut c);
    let vt = c.mk_ty(TyKind::Infer(InferVar::Ty(v)));
    ok(&mut inf, &mut c, vt, t0);
    let v = inf.new_ty_var(&mut c);
    let vt = c.mk_ty(TyKind::Infer(InferVar::Ty(v)));
    ok(&mut inf, &mut c, t0, vt);

    // Occurs check on general var.
    let v = inf.new_ty_var(&mut c);
    let vt = c.mk_ty(TyKind::Infer(InferVar::Ty(v)));
    let slice = c.mk_ty(TyKind::Slice(vt));
    err(&mut inf, &mut c, vt, slice);

    // A variable constrained to integer via general var kind path.
    let v = inf.new_ty_var(&mut c);
    let vt = c.mk_ty(TyKind::Infer(InferVar::Ty(v)));
    let iv = inf.new_int_var(&mut c);
    let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
    ok(&mut inf, &mut c, vt, it);
    // Now vt is bound to the int var; unifying with a concrete int should
    // re-unify through the bound var.
    ok(&mut inf, &mut c, vt, i32_ty);
}

#[test]
fn infer_ref_unify_deref_and_dynamic_arms() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);

    // Same-head refs (different region to avoid identity shortcut).
    let r1 = c.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let r2 = c.mk_ref(Region::Static, i32_ty, Mutability::Not);
    let res = inf.unify(&mut c, r1, r2, Span::DUMMY).unwrap();
    assert!(!res.is_empty());
    // Inner mismatch.
    let r3 = c.mk_ref(Region::Erased, u32_ty, Mutability::Not);
    err(&mut inf, &mut c, r1, r3);

    // Built-in Vec<T> -> [T] in both directions.
    let vec_id = AdtId::from_usize(1020);
    let vec_i32 = mk_adt(&mut c, vec_id, vec![GenericArg::Ty(i32_ty)]);
    let slice_i32 = c.mk_ty(TyKind::Slice(i32_ty));
    let rv = c.mk_ref(Region::Erased, vec_i32, Mutability::Not);
    let rs = c.mk_ref(Region::Erased, slice_i32, Mutability::Not);
    ok(&mut inf, &mut c, rv, rs);
    ok(&mut inf, &mut c, rs, rv);
    // Failing probe rolls back and yields an error.
    let slice_u32 = c.mk_ty(TyKind::Slice(u32_ty));
    let rs_u = c.mk_ref(Region::Erased, slice_u32, Mutability::Not);
    err(&mut inf, &mut c, rv, rs_u);

    // Registered deref coercion in both directions.
    let boxed_adt = AdtId::from_usize(4242);
    let boxed_i32 = mk_adt(&mut c, boxed_adt, vec![]);
    c.register_deref_impl(boxed_i32, i32_ty);
    let boxed_ref = c.mk_ref(Region::Erased, boxed_i32, Mutability::Not);
    let plain_ref = c.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    ok(&mut inf, &mut c, boxed_ref, plain_ref);
    ok(&mut inf, &mut c, plain_ref, boxed_ref);
    // Failing deref probe rolls back.
    let plain_ref_u = c.mk_ref(Region::Erased, u32_ty, Mutability::Not);
    err(&mut inf, &mut c, boxed_ref, plain_ref_u);

    // Bound-infer dynamic resolution path in Ref arm.
    let trait_id = TraitDefId::from_usize(77);
    let dyn_ty = mk_dyn_trait(&mut c, trait_id, i32_ty, Region::Static);
    let dyn_ref = c.mk_ref(Region::Erased, dyn_ty, Mutability::Not);
    // No impl registered -> concrete int does not implement the trait -> err.
    err(&mut inf, &mut c, dyn_ref, plain_ref);
    // Register the impl method to make implements_trait true.
    let fn_id = FnDefId::from_usize(909);
    c.register_impl_method(trait_id, i32_ty, c.resolver().intern("m"), fn_id);
    ok(&mut inf, &mut c, dyn_ref, plain_ref);
}

#[test]
fn infer_scalar_and_string_bridge_arms() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let f32_ty = c.mk_ty(TyKind::Float(FloatTy::F32));
    let f64_ty = c.mk_ty(TyKind::Float(FloatTy::F64));
    let int_i64 = c.mk_ty(TyKind::Int(IntTy::I64));
    let uint_u64 = c.mk_ty(TyKind::Uint(UintTy::U64));
    let bool_ty = bool_ty(&mut c);
    let char_ty = c.mk_ty(TyKind::Char);
    let string_ty = c.mk_ty(TyKind::String);
    let unit_ty = c.mk_ty(TyKind::Unit);

    ok(&mut inf, &mut c, i32_ty, i32_ty);
    err(&mut inf, &mut c, i32_ty, int_i64);
    ok(&mut inf, &mut c, u32_ty, u32_ty);
    err(&mut inf, &mut c, u32_ty, uint_u64);
    ok(&mut inf, &mut c, f32_ty, f32_ty);
    err(&mut inf, &mut c, f32_ty, f64_ty);
    ok(&mut inf, &mut c, bool_ty, bool_ty);
    err(&mut inf, &mut c, bool_ty, char_ty);
    ok(&mut inf, &mut c, char_ty, char_ty);
    ok(&mut inf, &mut c, string_ty, string_ty);
    ok(&mut inf, &mut c, unit_ty, unit_ty);

    // str <-> &str, and mismatching inner types (e.g. &i32 vs str).
    let ref_str = c.mk_ref(Region::Erased, string_ty, Mutability::Not);
    ok(&mut inf, &mut c, string_ty, ref_str);
    ok(&mut inf, &mut c, ref_str, string_ty);
    let ref_i32 = c.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    err(&mut inf, &mut c, string_ty, ref_i32);
    err(&mut inf, &mut c, ref_i32, string_ty);

    // String ADT 1050 bridge in both directions; other ADTs must not bridge.
    let str_adt = mk_adt(&mut c, AdtId::from_usize(1050), vec![]);
    let other_adt = mk_adt(&mut c, AdtId::from_usize(1051), vec![]);
    ok(&mut inf, &mut c, string_ty, str_adt);
    ok(&mut inf, &mut c, str_adt, string_ty);
    err(&mut inf, &mut c, string_ty, other_adt);
    err(&mut inf, &mut c, other_adt, string_ty);
}

#[test]
fn infer_tuple_and_array_arms() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let usz = c.mk_ty(TyKind::Uint(UintTy::Usize));
    let isz = c.mk_ty(TyKind::Int(IntTy::Isize));

    let t2a = mk_tuple(&mut c, vec![GenericArg::Ty(i32_ty), GenericArg::Ty(u32_ty)]);
    let t2b = mk_tuple(&mut c, vec![GenericArg::Ty(i32_ty), GenericArg::Ty(u32_ty)]);
    let t2c = mk_tuple(&mut c, vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
    let t1 = mk_tuple(&mut c, vec![GenericArg::Ty(i32_ty)]);
    let tlife = mk_tuple(&mut c, vec![GenericArg::Lifetime(Region::Static)]);
    let tlife2 = mk_tuple(&mut c, vec![GenericArg::Lifetime(Region::Erased)]);
    ok(&mut inf, &mut c, t2a, t2b);
    err(&mut inf, &mut c, t2a, t2c);
    err(&mut inf, &mut c, t2a, t1);
    err(&mut inf, &mut c, tlife, tlife2);

    let mk_len = |_c: &mut TyCtxMut, kind: ConstKind, ty: Ty| Const { kind, ty };
    let ci = mk_len(&mut c, ConstKind::Int(4), isz);
    let cu = mk_len(&mut c, ConstKind::Uint(4), usz);
    let cu2 = mk_len(&mut c, ConstKind::Uint(5), usz);
    let a_int4 = c.mk_ty(TyKind::Array(i32_ty, ci));
    let a_uint4 = c.mk_ty(TyKind::Array(i32_ty, cu));
    let a_uint5 = c.mk_ty(TyKind::Array(i32_ty, cu2));
    ok(&mut inf, &mut c, a_int4, a_uint4);
    // reversed int/uint direction
    ok(&mut inf, &mut c, a_uint4, a_int4);
    err(&mut inf, &mut c, a_int4, a_uint5);

    // Negative int must not unify with uint via cast.
    let neg = mk_len(&mut c, ConstKind::Int(-1), isz);
    let a_neg = c.mk_ty(TyKind::Array(i32_ty, neg));
    err(&mut inf, &mut c, a_neg, a_uint4);

    // Infer / Param / Error length shapes always unify.
    let c_inf = mk_len(&mut c, ConstKind::Infer(ConstVar::from_usize(0)), usz);
    let n_name = c.resolver().intern("N");
    let c_param = mk_len(
        &mut c,
        ConstKind::Param(ParamConst {
            index: 0,
            name: n_name,
        }),
        usz,
    );
    let c_err = mk_len(&mut c, ConstKind::Error, usz);
    let a_inf = c.mk_ty(TyKind::Array(i32_ty, c_inf));
    let a_param = c.mk_ty(TyKind::Array(i32_ty, c_param));
    let a_err = c.mk_ty(TyKind::Array(i32_ty, c_err));
    ok(&mut inf, &mut c, a_inf, a_uint5);
    ok(&mut inf, &mut c, a_param, a_uint5);
    ok(&mut inf, &mut c, a_err, a_uint5);

    // Fallback branch: Bool const with equal ty, and mismatched const kinds.
    let bty = bool_ty(&mut c);
    let cb1 = mk_len(&mut c, ConstKind::Bool(true), bty);
    let cb2 = mk_len(&mut c, ConstKind::Bool(true), bty);
    let cb3 = mk_len(&mut c, ConstKind::Bool(false), bty);
    let a_b1 = c.mk_ty(TyKind::Array(i32_ty, cb1));
    let a_b2 = c.mk_ty(TyKind::Array(i32_ty, cb2));
    let a_b3 = c.mk_ty(TyKind::Array(i32_ty, cb3));
    ok(&mut inf, &mut c, a_b1, a_b2);
    err(&mut inf, &mut c, a_b1, a_b3);

    // Array-to-slice unsizing both ways plus element mismatch.
    let slice_i32 = c.mk_ty(TyKind::Slice(i32_ty));
    let slice_u32 = c.mk_ty(TyKind::Slice(u32_ty));
    ok(&mut inf, &mut c, a_int4, slice_i32);
    ok(&mut inf, &mut c, slice_i32, a_int4);
    err(&mut inf, &mut c, a_int4, slice_u32);

    // Slice unify element mismatch.
    err(&mut inf, &mut c, slice_i32, slice_u32);

    // Raw pointer mutability ignored.
    let rn = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
    let rm = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Mut));
    ok(&mut inf, &mut c, rn, rm);
    let rm_u = c.mk_ty(TyKind::RawPtr(u32_ty, Mutability::Mut));
    err(&mut inf, &mut c, rn, rm_u);
}

fn fn_sig(
    c: &mut TyCtxMut,
    inputs: Vec<Ty>,
    output: Ty,
    c_variadic: bool,
    unsafety: Safety,
    abi: Abi,
) -> FnSig {
    FnSig {
        inputs: subst(c, inputs.into_iter().map(GenericArg::Ty).collect()),
        output,
        c_variadic,
        unsafety,
        abi,
    }
}

#[test]
fn infer_fn_ptr_arms() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let s = fn_sig(
        &mut c,
        vec![i32_ty],
        i32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );
    let s_unsafe = fn_sig(
        &mut c,
        vec![i32_ty],
        i32_ty,
        false,
        Safety::Unsafe,
        Abi::Glyim,
    );
    let s_var = fn_sig(&mut c, vec![i32_ty], i32_ty, true, Safety::Safe, Abi::Glyim);
    let s_abi = fn_sig(&mut c, vec![i32_ty], i32_ty, false, Safety::Safe, Abi::C);
    let s_two = fn_sig(
        &mut c,
        vec![i32_ty, i32_ty],
        i32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );
    let s_out = fn_sig(
        &mut c,
        vec![i32_ty],
        u32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );

    let a = c.mk_ty(TyKind::FnPtr(s.clone()));
    let b = c.mk_ty(TyKind::FnPtr(s.clone()));
    ok(&mut inf, &mut c, a, b);
    let a = c.mk_ty(TyKind::FnPtr(s.clone()));
    let b = c.mk_ty(TyKind::FnPtr(s_unsafe));
    err(&mut inf, &mut c, a, b);
    let a = c.mk_ty(TyKind::FnPtr(s.clone()));
    let b = c.mk_ty(TyKind::FnPtr(s_var));
    err(&mut inf, &mut c, a, b);
    let a = c.mk_ty(TyKind::FnPtr(s.clone()));
    let b = c.mk_ty(TyKind::FnPtr(s_abi));
    err(&mut inf, &mut c, a, b);
    let a = c.mk_ty(TyKind::FnPtr(s.clone()));
    let b = c.mk_ty(TyKind::FnPtr(s_two));
    err(&mut inf, &mut c, a, b);
    let a = c.mk_ty(TyKind::FnPtr(s.clone()));
    let b = c.mk_ty(TyKind::FnPtr(s_out));
    err(&mut inf, &mut c, a, b);

    // Argument kind mismatch (lifetime input vs type input).
    let life_sig = FnSig {
        inputs: subst(&mut c, vec![GenericArg::Lifetime(Region::Static)]),
        output: i32_ty,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    let a = c.mk_ty(TyKind::FnPtr(s));
    let b = c.mk_ty(TyKind::FnPtr(life_sig));
    err(&mut inf, &mut c, a, b);
}

#[test]
fn infer_adt_wellformed_and_unit_like() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);

    // Register a unit-like ADT with no fields/variants.
    let unit_id = AdtId::from_usize(5100);
    c.register_adt(
        unit_id,
        AdtDef {
            kind: AdtKind::Struct,
            fields: IndexVec::default(),
            variants: vec![],
            generic_params: vec![],
        },
    );
    let unit_def = AdtDef {
        kind: AdtKind::Struct,
        fields: IndexVec::default(),
        variants: vec![],
        generic_params: vec![],
    };
    let unit_id2 = AdtId::from_usize(5101);
    c.register_adt(unit_id2, unit_def);

    // An ADT with a field is not unit-like.
    let nonunit_id = AdtId::from_usize(5102);
    let mut fields: IndexVec<FieldIdx, FieldDef> = IndexVec::default();
    fields.push(FieldDef {
        name: c.resolver().intern("x"),
        ty: i32_ty,
    });
    c.register_adt(
        nonunit_id,
        AdtDef {
            kind: AdtKind::Struct,
            fields,
            variants: vec![],
            generic_params: vec![],
        },
    );

    let u1 = mk_adt(&mut c, unit_id, vec![]);
    let u2 = mk_adt(&mut c, unit_id2, vec![]);
    let n = mk_adt(&mut c, nonunit_id, vec![]);
    let same_unit = mk_adt(&mut c, unit_id, vec![GenericArg::Ty(i32_ty)]);
    let same_unit2 = mk_adt(&mut c, unit_id, vec![GenericArg::Ty(u32_ty)]);
    ok(&mut inf, &mut c, u1, u2);
    err(&mut inf, &mut c, u1, n);
    err(&mut inf, &mut c, same_unit, same_unit2);

    // Same id, different argument lengths.
    let adt_a = mk_adt(&mut c, unit_id, vec![GenericArg::Ty(i32_ty)]);
    let adt_b = mk_adt(&mut c, unit_id, vec![]);
    err(&mut inf, &mut c, adt_a, adt_b);
    // Same id, mismatched argument kinds.
    let adt_life = mk_adt(&mut c, unit_id, vec![GenericArg::Lifetime(Region::Static)]);
    err(&mut inf, &mut c, adt_a, adt_life);
}

#[test]
fn infer_fn_def_fn_ptr_and_closure_arms() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let bool_ty = bool_ty(&mut c);
    let sig = fn_sig(
        &mut c,
        vec![i32_ty],
        i32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );

    // FnDef -> FnPtr matching, mismatching, and missing registration.
    let id = FnDefId::from_usize(7100);
    c.register_fn_sig(id, sig.clone());
    let fd = mk_fndef(&mut c, id, vec![]);
    let fp = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, fd, fp);
    let fd2 = mk_fndef(&mut c, id, vec![]);
    let fp2 = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, fp2, fd2);
    let missing = mk_fndef(&mut c, FnDefId::from_usize(7101), vec![]);
    ok(&mut inf, &mut c, missing, fp);

    let sig_out = fn_sig(
        &mut c,
        vec![i32_ty],
        u32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );
    let fd = mk_fndef(&mut c, id, vec![]);
    let fp_out = c.mk_ty(TyKind::FnPtr(sig_out));
    err(&mut inf, &mut c, fd, fp_out);

    let sig_two = fn_sig(
        &mut c,
        vec![i32_ty, i32_ty],
        i32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );
    let fd = mk_fndef(&mut c, id, vec![]);
    let fp_two = c.mk_ty(TyKind::FnPtr(sig_two));
    err(&mut inf, &mut c, fd, fp_two);

    let fd = mk_fndef(&mut c, id, vec![]);
    let unsafe_sig = fn_sig(
        &mut c,
        vec![i32_ty],
        i32_ty,
        false,
        Safety::Unsafe,
        Abi::Glyim,
    );
    let fp_unsafe = c.mk_ty(TyKind::FnPtr(unsafe_sig));
    err(&mut inf, &mut c, fd, fp_unsafe);

    // Generic FnDef: registered sig has Param(0), substs supply i32.
    let p0 = param(&mut c, 0);
    let p0_in = subst(&mut c, vec![GenericArg::Ty(p0)]);
    let param_sig = FnSig {
        inputs: p0_in,
        output: p0,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    let gid = FnDefId::from_usize(7102);
    c.register_fn_sig(gid, param_sig);
    let gfd = mk_fndef(&mut c, gid, vec![GenericArg::Ty(i32_ty)]);
    let gfp = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, gfd, gfp);
    // Wrong substitution fails.
    let gfd_bad = mk_fndef(&mut c, gid, vec![GenericArg::Ty(u32_ty)]);
    let gfp2 = c.mk_ty(TyKind::FnPtr(sig.clone()));
    err(&mut inf, &mut c, gfd_bad, gfp2);

    // Closure -> FnPtr.
    let cid = ClosureId::from_usize(8100);
    c.register_closure_sig(cid, sig.clone());
    let clo = mk_closure(&mut c, cid, vec![]);
    let fp = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, clo, fp);
    let clo2 = mk_closure(&mut c, cid, vec![]);
    let fp2 = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, fp2, clo2);

    // Capturing closure: closure sig has capture first, fnptr describes call.
    let cap_sig = fn_sig(
        &mut c,
        vec![bool_ty, i32_ty],
        i32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );
    let cid2 = ClosureId::from_usize(8101);
    c.register_closure_sig(cid2, cap_sig);
    let cap_clo = mk_closure(&mut c, cid2, vec![]);
    let fp = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, cap_clo, fp);

    // Closure with fewer inputs than FnPtr inputs: get() returns None, no panic.
    let cid3 = ClosureId::from_usize(8102);
    let sig3 = fn_sig(&mut c, vec![], i32_ty, false, Safety::Safe, Abi::Glyim);
    c.register_closure_sig(cid3, sig3);
    let small_clo = mk_closure(&mut c, cid3, vec![]);
    let fp = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, small_clo, fp);

    // Closure output mismatch.
    let cid4 = ClosureId::from_usize(8103);
    let sig4 = fn_sig(
        &mut c,
        vec![i32_ty],
        u32_ty,
        false,
        Safety::Safe,
        Abi::Glyim,
    );
    c.register_closure_sig(cid4, sig4);
    let clo_bad_out = mk_closure(&mut c, cid4, vec![]);
    let fp = c.mk_ty(TyKind::FnPtr(sig.clone()));
    err(&mut inf, &mut c, clo_bad_out, fp);

    // Missing closure sig returns Ok.
    let no_sig = mk_closure(&mut c, ClosureId::from_usize(8104), vec![]);
    let fp = c.mk_ty(TyKind::FnPtr(sig.clone()));
    ok(&mut inf, &mut c, no_sig, fp);

    // Closure vs Closure: same id substs, different ids, count/kind mismatch.
    let a = mk_closure(&mut c, cid, vec![GenericArg::Ty(i32_ty)]);
    let b = mk_closure(&mut c, cid, vec![GenericArg::Ty(i32_ty)]);
    let a2 = mk_closure(&mut c, cid, vec![GenericArg::Ty(u32_ty)]);
    let other = mk_closure(&mut c, cid2, vec![GenericArg::Ty(i32_ty)]);
    ok(&mut inf, &mut c, a, b);
    err(&mut inf, &mut c, a, a2);
    err(&mut inf, &mut c, a, other);
    let a3 = mk_closure(&mut c, cid, vec![GenericArg::Ty(i32_ty)]);
    let empty = mk_closure(&mut c, cid, vec![]);
    err(&mut inf, &mut c, a3, empty);
    let life = mk_closure(&mut c, cid, vec![GenericArg::Lifetime(Region::Static)]);
    err(&mut inf, &mut c, a3, life);
}

#[test]
fn infer_fndef_fndef_and_opaque_and_projection_arms() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);

    let f1 = FnDefId::from_usize(7200);
    let f2 = FnDefId::from_usize(7201);
    let a = mk_fndef(&mut c, f1, vec![GenericArg::Ty(i32_ty)]);
    let b = mk_fndef(&mut c, f1, vec![GenericArg::Ty(i32_ty)]);
    let c1 = mk_fndef(&mut c, f1, vec![GenericArg::Ty(u32_ty)]);
    let d = mk_fndef(&mut c, f2, vec![GenericArg::Ty(i32_ty)]);
    let e = mk_fndef(&mut c, f1, vec![]);
    let l = mk_fndef(&mut c, f1, vec![GenericArg::Lifetime(Region::Static)]);
    ok(&mut inf, &mut c, a, b);
    err(&mut inf, &mut c, a, c1);
    err(&mut inf, &mut c, a, d);
    err(&mut inf, &mut c, a, e);
    err(&mut inf, &mut c, a, l);

    // Opaque.
    let o = OpaqueTyId::from_usize(1);
    let o2 = OpaqueTyId::from_usize(2);
    let a = mk_opaque(&mut c, o, vec![GenericArg::Ty(i32_ty)]);
    let b = mk_opaque(&mut c, o, vec![GenericArg::Ty(i32_ty)]);
    let c1 = mk_opaque(&mut c, o, vec![GenericArg::Ty(u32_ty)]);
    let d = mk_opaque(&mut c, o2, vec![GenericArg::Ty(i32_ty)]);
    let e = mk_opaque(&mut c, o, vec![]);
    let l = mk_opaque(&mut c, o, vec![GenericArg::Lifetime(Region::Static)]);
    ok(&mut inf, &mut c, a, b);
    err(&mut inf, &mut c, a, c1);
    err(&mut inf, &mut c, a, d);
    err(&mut inf, &mut c, a, e);
    err(&mut inf, &mut c, a, l);

    // Projection.
    let tid = TraitDefId::from_usize(900);
    let item = c.resolver().intern("Item");
    let other = c.resolver().intern("Other");
    let a = mk_proj(&mut c, tid, item, vec![GenericArg::Ty(i32_ty)]);
    let b = mk_proj(&mut c, tid, item, vec![GenericArg::Ty(i32_ty)]);
    let c1 = mk_proj(&mut c, tid, item, vec![GenericArg::Ty(u32_ty)]);
    let d = mk_proj(&mut c, tid, other, vec![GenericArg::Ty(i32_ty)]);
    let d2 = mk_proj(
        &mut c,
        TraitDefId::from_usize(901),
        item,
        vec![GenericArg::Ty(i32_ty)],
    );
    let e = mk_proj(&mut c, tid, item, vec![]);
    let l = mk_proj(
        &mut c,
        tid,
        item,
        vec![GenericArg::Lifetime(Region::Static)],
    );
    ok(&mut inf, &mut c, a, b);
    err(&mut inf, &mut c, a, c1);
    err(&mut inf, &mut c, a, d);
    err(&mut inf, &mut c, a, d2);
    err(&mut inf, &mut c, a, e);
    err(&mut inf, &mut c, a, l);
}

#[test]
fn infer_ref_to_rawptr_mutability_matrix() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let not = c.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let mutr = c.mk_ref(Region::Erased, i32_ty, Mutability::Mut);
    let p_not = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
    let p_mut = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Mut));
    let p_u = c.mk_ty(TyKind::RawPtr(u32_ty, Mutability::Not));

    ok(&mut inf, &mut c, not, p_not);
    ok(&mut inf, &mut c, p_not, not);
    ok(&mut inf, &mut c, mutr, p_mut);
    ok(&mut inf, &mut c, p_mut, mutr);
    ok(&mut inf, &mut c, mutr, p_not);
    ok(&mut inf, &mut c, p_not, mutr);
    err(&mut inf, &mut c, not, p_mut);
    err(&mut inf, &mut c, p_mut, not);
    err(&mut inf, &mut c, not, p_u);
}

#[test]
fn infer_dynamic_vs_concrete_and_dynamic_vs_dynamic() {
    let mut c = test_ty_ctx();
    let mut inf = InferenceTable::new();
    let i32_ty = i32_ty(&mut c);
    let u32_ty = u32_ty(&mut c);
    let tid = TraitDefId::from_usize(60);
    let dyn_i32 = mk_dyn_trait(&mut c, tid, i32_ty, Region::Static);

    // Concrete does not implement trait -> Err.
    err(&mut inf, &mut c, dyn_i32, i32_ty);
    err(&mut inf, &mut c, i32_ty, dyn_i32);

    // Register the impl method: concrete i32 now implements the trait.
    let fn_id = FnDefId::from_usize(61);
    c.register_impl_method(tid, i32_ty, c.resolver().intern("m"), fn_id);
    ok(&mut inf, &mut c, dyn_i32, i32_ty);
    ok(&mut inf, &mut c, i32_ty, dyn_i32);
    err(&mut inf, &mut c, dyn_i32, u32_ty);

    // Dynamic with only a non-trait predicate: trait_ids empty -> Err.
    let dyn_wf = make_dynamic(&mut c, vec![Predicate::WellFormed(i32_ty)], Region::Static);
    err(&mut inf, &mut c, dyn_wf, i32_ty);

    // Rigid Param/Infer concretes are rejected.
    let t = param(&mut c, 0);
    err(&mut inf, &mut c, dyn_i32, t);
    err(&mut inf, &mut c, t, dyn_i32);

    // Dynamic vs Dynamic arms.
    let p1 = Predicate::Trait(trait_pred(&mut c, tid, i32_ty));
    let d1 = make_dynamic(&mut c, vec![p1.clone()], Region::Static);
    let d2 = make_dynamic(&mut c, vec![p1.clone()], Region::Erased);
    err(&mut inf, &mut c, d1, d2); // region mismatch

    let p_other_trait = Predicate::Trait(trait_pred(&mut c, TraitDefId::from_usize(62), i32_ty));
    let d3 = make_dynamic(&mut c, vec![p_other_trait], Region::Static);
    err(&mut inf, &mut c, d1, d3); // trait mismatch

    let d4 = make_dynamic(&mut c, vec![p1.clone(), p1.clone()], Region::Static);
    err(&mut inf, &mut c, d1, d4); // predicate count mismatch

    // Trait substitution lists: count mismatch, and Ty/Lifetime/Const paths.
    let a = mk_dyn_trait_args(&mut c, tid, vec![GenericArg::Ty(i32_ty)], Region::Static);
    let b = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)],
        Region::Static,
    );
    err(&mut inf, &mut c, a, b); // args count mismatch

    let a = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Lifetime(Region::Static)],
        Region::Static,
    );
    let b = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Lifetime(Region::Static)],
        Region::Static,
    );
    ok(&mut inf, &mut c, a, b);
    let a = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Lifetime(Region::Static)],
        Region::Static,
    );
    let b = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Lifetime(Region::Erased)],
        Region::Static,
    );
    let res = inf.unify(&mut c, a, b, Span::DUMMY).unwrap();
    assert!(!res.is_empty());

    let ca = Const {
        kind: ConstKind::Uint(1),
        ty: c.mk_ty(TyKind::Uint(UintTy::Usize)),
    };
    let cb = Const {
        kind: ConstKind::Uint(1),
        ty: c.mk_ty(TyKind::Uint(UintTy::Usize)),
    };
    let cc = Const {
        kind: ConstKind::Uint(2),
        ty: c.mk_ty(TyKind::Uint(UintTy::Usize)),
    };
    let a = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Const(ca.clone())],
        Region::Static,
    );
    let b = mk_dyn_trait_args(&mut c, tid, vec![GenericArg::Const(cb)], Region::Static);
    ok(&mut inf, &mut c, a, b);
    let a = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Const(ca.clone())],
        Region::Static,
    );
    let b = mk_dyn_trait_args(&mut c, tid, vec![GenericArg::Const(cc)], Region::Static);
    err(&mut inf, &mut c, a, b);
    // Kind mismatch.
    let a = mk_dyn_trait_args(&mut c, tid, vec![GenericArg::Ty(i32_ty)], Region::Static);
    let b = mk_dyn_trait_args(
        &mut c,
        tid,
        vec![GenericArg::Lifetime(Region::Static)],
        Region::Static,
    );
    err(&mut inf, &mut c, a, b);

    // Predicate::RegionOutlives equal/different.
    let ro = |a: Region, b: Region| Predicate::RegionOutlives(RegionOutlivesPredicate { a, b });
    let a = make_dynamic(
        &mut c,
        vec![ro(Region::Static, Region::Static)],
        Region::Static,
    );
    let b = make_dynamic(
        &mut c,
        vec![ro(Region::Static, Region::Static)],
        Region::Static,
    );
    ok(&mut inf, &mut c, a, b);
    let a = make_dynamic(
        &mut c,
        vec![ro(Region::Static, Region::Static)],
        Region::Static,
    );
    let b = make_dynamic(
        &mut c,
        vec![ro(Region::Static, Region::Erased)],
        Region::Static,
    );
    let res = inf.unify(&mut c, a, b, Span::DUMMY).unwrap();
    assert!(!res.is_empty());

    // TypeOutlives equal/different.
    let to = |ty: Ty, region: Region| Predicate::TypeOutlives(TypeOutlivesPredicate { ty, region });
    let a = make_dynamic(&mut c, vec![to(i32_ty, Region::Static)], Region::Static);
    let b = make_dynamic(&mut c, vec![to(i32_ty, Region::Static)], Region::Static);
    ok(&mut inf, &mut c, a, b);
    let a = make_dynamic(&mut c, vec![to(i32_ty, Region::Static)], Region::Static);
    let b = make_dynamic(&mut c, vec![to(u32_ty, Region::Erased)], Region::Static);
    let res = inf.unify(&mut c, a, b, Span::DUMMY).unwrap();
    assert_eq!(res.len(), 2);

    // WellFormed equal/different.
    let a = make_dynamic(&mut c, vec![Predicate::WellFormed(i32_ty)], Region::Static);
    let b = make_dynamic(&mut c, vec![Predicate::WellFormed(i32_ty)], Region::Static);
    ok(&mut inf, &mut c, a, b);
    let a = make_dynamic(&mut c, vec![Predicate::WellFormed(i32_ty)], Region::Static);
    let b = make_dynamic(&mut c, vec![Predicate::WellFormed(u32_ty)], Region::Static);
    err(&mut inf, &mut c, a, b);

    // Coerce equal/different.
    let a = make_dynamic(
        &mut c,
        vec![Predicate::Coerce(i32_ty, i32_ty)],
        Region::Static,
    );
    let b = make_dynamic(
        &mut c,
        vec![Predicate::Coerce(i32_ty, i32_ty)],
        Region::Static,
    );
    ok(&mut inf, &mut c, a, b);
    let a = make_dynamic(
        &mut c,
        vec![Predicate::Coerce(i32_ty, i32_ty)],
        Region::Static,
    );
    let b = make_dynamic(
        &mut c,
        vec![Predicate::Coerce(u32_ty, u32_ty)],
        Region::Static,
    );
    err(&mut inf, &mut c, a, b);

    // Predicate kind mismatch.
    let a = make_dynamic(&mut c, vec![Predicate::WellFormed(i32_ty)], Region::Static);
    let b = make_dynamic(
        &mut c,
        vec![Predicate::Coerce(i32_ty, i32_ty)],
        Region::Static,
    );
    err(&mut inf, &mut c, a, b);
}
