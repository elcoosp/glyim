//! Coherence checker tests.

use crate::coherence::{CoherenceChecker, ResolvedImplHeader};
use glyim_core::arena::IndexVec;
use glyim_core::def_id::{CrateId, LocalDefId, TraitDefId};
use glyim_core::interner::Interner;
use glyim_core::primitives::{FloatTy, IntTy, Mutability, UintTy, Visibility};
use glyim_def_map::{CrateDefMap, ItemScope, ModuleData, ModuleId, ModuleOrigin};
use glyim_hir::{GenericParam, GenericParamKind, ImplItem, Path, TypeRef};
use glyim_span::Span;
use glyim_type::{ImplPolarity, ParamTy, Substitution, Ty, TyCtxMut, TyKind};

// ---- Helpers ----

fn global_interner() -> Interner {
    Interner::new()
}

fn make_ty_ctx() -> TyCtxMut {
    TyCtxMut::new(global_interner())
}

fn type_ref_to_ty(
    type_ref: &TypeRef,
    interner: &Interner,
    ctx: &mut TyCtxMut,
    def_map: &CrateDefMap,
) -> Ty {
    match type_ref {
        TypeRef::Path(p) => {
            let name = p.as_name().or_else(|| p.segments.first().map(|s| s.name));
            let name = match name {
                Some(n) => n,
                None => return Ty::UNKNOWN,
            };
            let is_generic = false; // self-type params aren't expressed here
            let _ = is_generic;
            if let Some(seg) = p.segments.first()
                && let Some(args) = &seg.generic_args
            {
                // Generic ADT: `Name<Arg1, Arg2, ...>`.
                let adt_id = match def_map.modules[def_map.root].scope.resolve(name) {
                    Some(res) => glyim_core::def_id::AdtId::from_usize(res.0.index()),
                    None => return Ty::UNKNOWN,
                };
                let generic_args: Vec<glyim_type::GenericArg> = args
                    .iter()
                    .map(|a| glyim_type::GenericArg::Ty(type_ref_to_ty(a, interner, ctx, def_map)))
                    .collect();
                let substs = ctx.intern_substitution(generic_args);
                return ctx.mk_ty(TyKind::Adt(adt_id, substs));
            }
            if let Some(res) = def_map.modules[def_map.root].scope.resolve(name) {
                let adt_id = glyim_core::def_id::AdtId::from_usize(res.0.index());
                let substs = ctx.intern_substitution(vec![]);
                ctx.mk_ty(TyKind::Adt(adt_id, substs))
            } else {
                let s = interner.resolve(name);
                match s {
                    "i8" => ctx.mk_ty(TyKind::Int(IntTy::I8)),
                    "i16" => ctx.mk_ty(TyKind::Int(IntTy::I16)),
                    "i32" => ctx.mk_ty(TyKind::Int(IntTy::I32)),
                    "i64" => ctx.mk_ty(TyKind::Int(IntTy::I64)),
                    "isize" => ctx.mk_ty(TyKind::Int(IntTy::Isize)),
                    "u8" => ctx.mk_ty(TyKind::Uint(UintTy::U8)),
                    "u16" => ctx.mk_ty(TyKind::Uint(UintTy::U16)),
                    "u32" => ctx.mk_ty(TyKind::Uint(UintTy::U32)),
                    "u64" => ctx.mk_ty(TyKind::Uint(UintTy::U64)),
                    "usize" => ctx.mk_ty(TyKind::Uint(UintTy::Usize)),
                    "f32" => ctx.mk_ty(TyKind::Float(FloatTy::F32)),
                    "f64" => ctx.mk_ty(TyKind::Float(FloatTy::F64)),
                    "bool" => Ty::BOOL,
                    _ => Ty::UNKNOWN,
                }
            }
        }
        _ => Ty::UNKNOWN,
    }
}

fn impl_item_to_header(
    impl_item: &ImplItem,
    _interner: &mut Interner,
    ctx: &mut TyCtxMut,
    def_map: &CrateDefMap,
) -> ResolvedImplHeader {
    let trait_name = impl_item
        .trait_ref
        .as_ref()
        .and_then(glyim_hir::Path::as_name);

    let trait_def_id = if let Some(name) = trait_name {
        def_map.modules[def_map.root]
            .scope
            .resolve(name)
            .map(|res| TraitDefId::from_usize(res.0.index()))
    } else {
        None
    };

    // Generic self-type parameters (e.g. blanket `impl Trait for T`) must
    // become `TyKind::Param`, not be resolved as a named type.
    let self_ty = if let TypeRef::Path(p) = &impl_item.self_ty {
        if let Some(name) = p.as_name() {
            let is_generic = impl_item.generic_params.iter().any(|gp| gp.name == name);
            if is_generic {
                let idx = impl_item
                    .generic_params
                    .iter()
                    .position(|gp| gp.name == name)
                    .unwrap() as u32;
                ctx.mk_ty(TyKind::Param(ParamTy { index: idx, name }))
            } else {
                type_ref_to_ty(&impl_item.self_ty, _interner, ctx, def_map)
            }
        } else {
            type_ref_to_ty(&impl_item.self_ty, _interner, ctx, def_map)
        }
    } else {
        type_ref_to_ty(&impl_item.self_ty, _interner, ctx, def_map)
    };

    let self_type_name = match &impl_item.self_ty {
        TypeRef::Path(p) => p
            .as_name()
            .filter(|name| def_map.modules[def_map.root].scope.resolve(*name).is_some()),
        _ => None,
    };

    let generic_param_names = impl_item.generic_params.iter().map(|p| p.name).collect();

    ResolvedImplHeader {
        trait_def_id,
        trait_name,
        trait_substs: Substitution::empty(),
        self_ty,
        self_type_name,
        generic_param_names,
        polarity: ImplPolarity::Positive,
        span: Span::DUMMY,
    }
}

fn build_def_map(
    interner: &mut Interner,
    krate: CrateId,
    local_type_names: &[&str],
) -> CrateDefMap {
    let mut scope = ItemScope::default();
    for (i, &name_str) in local_type_names.iter().enumerate() {
        let name = interner.intern(name_str);
        scope.types.insert(
            name,
            (LocalDefId::from_usize(i), Visibility::Public, Span::DUMMY),
        );
    }
    let root_id = ModuleId::from_usize(0);
    let root_data = ModuleData {
        parent: None,
        children: vec![],
        scope,
        origin: ModuleOrigin::CrateRoot,
        span: Span::DUMMY,
        def_id: LocalDefId::from_usize(0),
        visibility: Visibility::Public,
    };
    let mut modules = IndexVec::new();
    modules.push(root_data);
    CrateDefMap {
        root: root_id,
        modules,
        krate,
        interner: interner.clone(),
        variant_map: rustc_hash::FxHashMap::default(),
        max_local_def_id: 0,
        def_to_module: rustc_hash::FxHashMap::default(),
    }
}

fn make_impl_item(interner: &mut Interner, trait_name: &str, self_ty_name: &str) -> ImplItem {
    let trait_path = Path::from_single(interner.intern(trait_name));
    let self_ty_path = Path::from_single(interner.intern(self_ty_name));
    ImplItem {
        trait_ref: Some(trait_path),
        self_ty: TypeRef::Path(self_ty_path),
        methods: vec![],
        generic_params: vec![],
        where_clauses: vec![],
        associated_types: vec![],
    }
}

fn make_blanket_impl_item(interner: &mut Interner, trait_name: &str, param_name: &str) -> ImplItem {
    let param = interner.intern(param_name);
    ImplItem {
        trait_ref: Some(Path::from_single(interner.intern(trait_name))),
        self_ty: TypeRef::Path(Path::from_single(param)),
        methods: vec![],
        generic_params: vec![GenericParam {
            name: param,
            kind: GenericParamKind::Type {
                default: None,
                bounds: Vec::new(),
            },
            span: Span::DUMMY,
        }],
        where_clauses: vec![],
        associated_types: vec![],
    }
}

// ---- Tests ----

#[test]
fn t01_duplicate_impl_should_error() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["MyType", "Send"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let impl1 = make_impl_item(&mut interner, "Send", "MyType");
    let impl2 = make_impl_item(&mut interner, "Send", "MyType");

    let result1 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&impl1, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(result1.is_ok(), "first impl should be accepted");

    let result2 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&impl2, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(result2.is_err(), "duplicate impl should be rejected");
    let errors = result2.unwrap_err();
    assert!(!errors.is_empty());
    let msg = &errors[0].message;
    assert!(msg.contains("conflict") || msg.contains("overlap") || msg.contains("duplicate"));
}

#[test]
fn t02_orphan_rule_foreign_trait_foreign_type_error() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &[]);
    let mut ctx = make_ty_ctx();
    let _infer = glyim_solve::InferenceTable::new();
    let checker = CoherenceChecker::new(&def_map);

    let impl_item = make_impl_item(&mut interner, "ForeignTrait", "ForeignType");
    let result = checker.check_orphan_rule(&impl_item_to_header(
        &impl_item,
        &mut interner,
        &mut ctx,
        &def_map,
    ));
    assert!(
        result.is_err(),
        "orphan rule should reject foreign trait + foreign type"
    );
    let errors = result.unwrap_err();
    assert!(errors[0].message.contains("orphan rule"));
}

#[test]
fn t03_blanket_impl_conflicts_with_concrete() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["MyTrait"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let concrete = make_impl_item(&mut interner, "MyTrait", "i32");
    let blanket = make_blanket_impl_item(&mut interner, "MyTrait", "T");

    checker
        .check_and_register_impl_compat(
            &impl_item_to_header(&concrete, &mut interner, &mut ctx, &def_map),
            ImplPolarity::Positive,
            &mut ctx,
            &mut infer,
        )
        .unwrap();

    let result = checker.check_and_register_impl_compat(
        &impl_item_to_header(&blanket, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(
        result.is_err(),
        "blanket impl should conflict with concrete"
    );
}

#[test]
fn t04_valid_orphan_foreign_trait_local_type() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["LocalType"]);
    let mut ctx = make_ty_ctx();
    let checker = CoherenceChecker::new(&def_map);

    let impl_item = make_impl_item(&mut interner, "ForeignTrait", "LocalType");
    let result = checker.check_orphan_rule(&impl_item_to_header(
        &impl_item,
        &mut interner,
        &mut ctx,
        &def_map,
    ));
    assert!(
        result.is_ok(),
        "orphan rule should accept foreign trait + local type"
    );
}

#[test]
fn t05_negative_impl_overrides_auto_trait() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["MyType", "Send"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let neg_impl = make_impl_item(&mut interner, "Send", "MyType");
    let result = checker.check_and_register_impl_compat(
        &impl_item_to_header(&neg_impl, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Negative,
        &mut ctx,
        &mut infer,
    );
    assert!(result.is_ok(), "negative impl should be allowed");
}

#[test]
fn t06_duplicate_with_different_polarity_error() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["MyType", "Send"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let pos_impl = make_impl_item(&mut interner, "Send", "MyType");
    let neg_impl = make_impl_item(&mut interner, "Send", "MyType");

    checker
        .check_and_register_impl_compat(
            &impl_item_to_header(&pos_impl, &mut interner, &mut ctx, &def_map),
            ImplPolarity::Positive,
            &mut ctx,
            &mut infer,
        )
        .unwrap();

    let result = checker.check_and_register_impl_compat(
        &impl_item_to_header(&neg_impl, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Negative,
        &mut ctx,
        &mut infer,
    );
    assert!(
        result.is_err(),
        "impl with opposite polarity should conflict"
    );
}

#[test]
fn t07_orphan_local_trait_foreign_type_allowed() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["MyTrait"]);
    let mut ctx = make_ty_ctx();
    let checker = CoherenceChecker::new(&def_map);

    let impl_item = make_impl_item(&mut interner, "MyTrait", "ForeignType");
    let result = checker.check_orphan_rule(&impl_item_to_header(
        &impl_item,
        &mut interner,
        &mut ctx,
        &def_map,
    ));
    assert!(
        result.is_ok(),
        "orphan rule should allow local trait on foreign type"
    );
}

#[test]
fn t08_two_non_overlapping_blanket_impls_allowed() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["From"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let blanket_a = make_blanket_impl_item(&mut interner, "From", "A");
    let blanket_b = make_blanket_impl_item(&mut interner, "From", "B");

    let r1 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&blanket_a, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(r1.is_ok(), "first blanket impl should be accepted");

    let r2 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&blanket_b, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(
        r2.is_ok(),
        "second blanket impl with different param should be accepted"
    );
}

#[test]
fn t09_negative_impl_orphan_error() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &[]);
    let mut ctx = make_ty_ctx();
    let checker = CoherenceChecker::new(&def_map);

    let neg_impl = make_impl_item(&mut interner, "ForeignTrait", "ForeignType");
    let result = checker.check_orphan_rule(&impl_item_to_header(
        &neg_impl,
        &mut interner,
        &mut ctx,
        &def_map,
    ));
    assert!(
        result.is_err(),
        "negative impl for foreign trait + foreign type should violate orphan rule"
    );
}

#[test]
fn t10_different_traits_no_conflict() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["MyType", "TraitA", "TraitB"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let impl_trait_a = make_impl_item(&mut interner, "TraitA", "MyType");
    let impl_trait_b = make_impl_item(&mut interner, "TraitB", "MyType");

    let r1 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&impl_trait_a, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    let r2 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&impl_trait_b, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(r1.is_ok(), "impl for TraitA should be accepted");
    assert!(r2.is_ok(), "impl for TraitB should be accepted");
}

/// Build an `impl Trait for Adt<Args...>` impl item with generic self-type
/// arguments (e.g. `Vec<i32>`).
fn make_generic_impl_item(
    interner: &mut Interner,
    trait_name: &str,
    self_ty_name: &str,
    arg_names: &[&str],
) -> ImplItem {
    let arg_ty_refs: Vec<TypeRef> = arg_names
        .iter()
        .map(|n| TypeRef::Path(Path::from_single(interner.intern(n))))
        .collect();
    let self_ty_path = Path {
        segments: vec![glyim_hir::PathSegment {
            name: interner.intern(self_ty_name),
            generic_args: Some(arg_ty_refs),
        }],
        kind: glyim_core::path::PathKind::Plain,
    };
    ImplItem {
        trait_ref: Some(Path::from_single(interner.intern(trait_name))),
        self_ty: glyim_hir::TypeRef::Path(self_ty_path),
        methods: vec![],
        generic_params: vec![],
        where_clauses: vec![],
        associated_types: vec![],
    }
}

#[test]
fn t11_distinct_generic_args_do_not_overlap() {
    // Regression for Tier 2.1: `impl Foo for Vec<i32>` and
    // `impl Foo for Vec<String>` must NOT be treated as overlapping.
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["Foo", "Vec", "String"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let impl_i32 = make_generic_impl_item(&mut interner, "Foo", "Vec", &["i32"]);
    let impl_string = make_generic_impl_item(&mut interner, "Foo", "Vec", &["String"]);

    let r1 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&impl_i32, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(r1.is_ok(), "impl Foo for Vec<i32> should be accepted");

    let r2 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&impl_string, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(
        r2.is_ok(),
        "impl Foo for Vec<String> must NOT overlap impl Foo for Vec<i32>"
    );
}

#[test]
fn t12_same_generic_args_do_overlap() {
    // Sanity check: two impls with identical generic self types still conflict.
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["Foo", "Vec", "String"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);

    let impl_a = make_generic_impl_item(&mut interner, "Foo", "Vec", &["i32"]);
    let impl_b = make_generic_impl_item(&mut interner, "Foo", "Vec", &["i32"]);

    checker
        .check_and_register_impl_compat(
            &impl_item_to_header(&impl_a, &mut interner, &mut ctx, &def_map),
            ImplPolarity::Positive,
            &mut ctx,
            &mut infer,
        )
        .unwrap();

    let r2 = checker.check_and_register_impl_compat(
        &impl_item_to_header(&impl_b, &mut interner, &mut ctx, &def_map),
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(
        r2.is_err(),
        "two impl Foo for Vec<i32> must conflict (overlap)"
    );
}

// ---- structural type-shape overlap coverage ----

fn shape_header(interner: &mut Interner, trait_id: TraitDefId, self_ty: Ty) -> ResolvedImplHeader {
    ResolvedImplHeader {
        trait_def_id: Some(trait_id),
        trait_name: Some(interner.intern("Foo")),
        trait_substs: Substitution::empty(),
        self_ty,
        self_type_name: None,
        generic_param_names: vec![],
        polarity: ImplPolarity::Positive,
        span: Span::DUMMY,
    }
}

fn register_ty_pair(
    build: impl FnOnce(&mut TyCtxMut) -> (Ty, Ty),
) -> (
    Result<(), Vec<glyim_diag::GlyimDiagnostic>>,
    Result<(), Vec<glyim_diag::GlyimDiagnostic>>,
) {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["Foo"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);
    let trait_id = TraitDefId::from_usize(0);
    let (a, b) = build(&mut ctx);
    let h1 = shape_header(&mut interner, trait_id, a);
    let h2 = shape_header(&mut interner, trait_id, b);
    let r1 =
        checker.check_and_register_impl_compat(&h1, ImplPolarity::Positive, &mut ctx, &mut infer);
    let r2 =
        checker.check_and_register_impl_compat(&h2, ImplPolarity::Positive, &mut ctx, &mut infer);
    (r1, r2)
}

fn mk_ty(ctx: &mut TyCtxMut, kind: TyKind) -> Ty {
    ctx.mk_ty(kind)
}

fn mk_tuple(ctx: &mut TyCtxMut, elems: Vec<Ty>) -> Ty {
    let args: Vec<glyim_type::GenericArg> =
        elems.into_iter().map(glyim_type::GenericArg::Ty).collect();
    let s = ctx.intern_substitution(args);
    ctx.mk_ty(TyKind::Tuple(s))
}

#[test]
fn overlap_ref_shared_same_overlaps() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        (
            mk_ty(
                ctx,
                TyKind::Ref(glyim_type::Region::Erased, i, Mutability::Not),
            ),
            mk_ty(
                ctx,
                TyKind::Ref(glyim_type::Region::Erased, i, Mutability::Not),
            ),
        )
    });
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for &i32 must overlap");
}

#[test]
fn overlap_ref_shared_vs_mut_distinct() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        (
            mk_ty(
                ctx,
                TyKind::Ref(glyim_type::Region::Erased, i, Mutability::Not),
            ),
            mk_ty(
                ctx,
                TyKind::Ref(glyim_type::Region::Erased, i, Mutability::Mut),
            ),
        )
    });
    assert!(r1.is_ok());
    assert!(r2.is_ok(), "&i32 and &mut i32 must not overlap");
}

#[test]
fn overlap_raw_ptr_same_overlaps() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        (
            mk_ty(ctx, TyKind::RawPtr(i, Mutability::Not)),
            mk_ty(ctx, TyKind::RawPtr(i, Mutability::Not)),
        )
    });
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for *const i32 must overlap");
}

#[test]
fn overlap_raw_ptr_mutability_distinct() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        (
            mk_ty(ctx, TyKind::RawPtr(i, Mutability::Not)),
            mk_ty(ctx, TyKind::RawPtr(i, Mutability::Mut)),
        )
    });
    assert!(r1.is_ok());
    assert!(r2.is_ok(), "*const i32 and *mut i32 must not overlap");
}

#[test]
fn overlap_slice_same_overlaps() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        (mk_ty(ctx, TyKind::Slice(i)), mk_ty(ctx, TyKind::Slice(i)))
    });
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for [i32] must overlap");
}

#[test]
fn overlap_array_same_overlaps() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        let len = glyim_type::Const {
            kind: glyim_type::ConstKind::Int(2),
            ty: mk_ty(ctx, TyKind::Uint(UintTy::Usize)),
        };
        (
            mk_ty(ctx, TyKind::Array(i, len.clone())),
            mk_ty(ctx, TyKind::Array(i, len.clone())),
        )
    });
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for [i32; 2] must overlap");
}

#[test]
fn overlap_tuple_same_overlaps() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        let b = Ty::BOOL;
        (mk_tuple(ctx, vec![i, b]), mk_tuple(ctx, vec![i, b]))
    });
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for (i32, bool) must overlap");
}

#[test]
fn overlap_tuple_distinct_elem_distinct() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        let b = Ty::BOOL;
        (mk_tuple(ctx, vec![i, b]), mk_tuple(ctx, vec![i, i]))
    });
    assert!(r1.is_ok());
    assert!(r2.is_ok(), "(i32, bool) and (i32, i32) must not overlap");
}

#[test]
fn overlap_tuple_arity_distinct() {
    let (r1, r2) = register_ty_pair(|ctx| {
        let i = mk_ty(ctx, TyKind::Int(IntTy::I32));
        let b = Ty::BOOL;
        (mk_tuple(ctx, vec![i, b]), mk_tuple(ctx, vec![i]))
    });
    assert!(r1.is_ok());
    assert!(r2.is_ok(), "tuples of different arity must not overlap");
}

#[test]
fn overlap_uint_same_overlaps_distinct_distinct() {
    let (r1, r2) = register_ty_pair(|ctx| {
        (
            mk_ty(ctx, TyKind::Uint(UintTy::U32)),
            mk_ty(ctx, TyKind::Uint(UintTy::U32)),
        )
    });
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for u32 must overlap");
    let (r3, r4) = register_ty_pair(|ctx| {
        (
            mk_ty(ctx, TyKind::Uint(UintTy::U32)),
            mk_ty(ctx, TyKind::Uint(UintTy::U64)),
        )
    });
    assert!(r3.is_ok());
    assert!(r4.is_ok(), "u32 and u64 impls must not overlap");
}

#[test]
fn overlap_float_same_overlaps_distinct_distinct() {
    let (r1, r2) = register_ty_pair(|ctx| {
        (
            mk_ty(ctx, TyKind::Float(FloatTy::F32)),
            mk_ty(ctx, TyKind::Float(FloatTy::F32)),
        )
    });
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for f32 must overlap");
    let (r3, r4) = register_ty_pair(|ctx| {
        (
            mk_ty(ctx, TyKind::Float(FloatTy::F32)),
            mk_ty(ctx, TyKind::Float(FloatTy::F64)),
        )
    });
    assert!(r3.is_ok());
    assert!(r4.is_ok(), "f32 and f64 impls must not overlap");
}

#[test]
fn overlap_bool_same_overlaps() {
    let (r1, r2) = register_ty_pair(|_ctx| (Ty::BOOL, Ty::BOOL));
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for bool must overlap");
}

#[test]
fn overlap_char_same_overlaps() {
    let (r1, r2) = register_ty_pair(|ctx| (mk_ty(ctx, TyKind::Char), mk_ty(ctx, TyKind::Char)));
    assert!(r1.is_ok());
    assert!(r2.is_err(), "two impls for char must overlap");
}

#[test]
fn negative_impl_then_positive_does_not_overlap() {
    let local_krate = CrateId::from_usize(0);
    let mut interner = global_interner();
    let def_map = build_def_map(&mut interner, local_krate, &["Foo", "MyType"]);
    let mut ctx = make_ty_ctx();
    let mut infer = glyim_solve::InferenceTable::new();
    let mut checker = CoherenceChecker::new(&def_map);
    let item = make_impl_item(&mut interner, "Foo", "MyType");
    let header = impl_item_to_header(&item, &mut interner, &mut ctx, &def_map);
    checker
        .check_and_register_impl_compat(&header, ImplPolarity::Negative, &mut ctx, &mut infer)
        .unwrap();
    let r = checker.check_and_register_impl_compat(
        &header,
        ImplPolarity::Positive,
        &mut ctx,
        &mut infer,
    );
    assert!(
        r.is_ok(),
        "negative impl must not conflict with positive impl"
    );
}
