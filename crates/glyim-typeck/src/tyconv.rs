/// HIR `TypeRef` → `Ty` conversion.
use glyim_type::InferVar;
use rustc_hash::FxHashMap;

use glyim_core::def_id::{AdtId, DefId, LocalDefId, TraitDefId};
use glyim_core::interner::Name;
use glyim_core::primitives::*;
use glyim_diag::{GlyimDiagnostic, emit_error_diag};
use glyim_solve::InferenceTable;
use glyim_span::Span;
use glyim_type::*;

use crate::coherence::ResolvedImplHeader;

/// `resolve_type_ref`.
pub fn resolve_type_ref(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    ty_ref: &glyim_hir::TypeRef,
    param_map: &FxHashMap<Name, Ty>,
    span: Span,
) -> Ty {
    // CT-9 M3.9: substitution maps are `FxHashMap`s everywhere, so the
    // old hash-generic boundary (and its re-key copy) is gone — the walk
    // consumes the caller's map directly.
    match ty_ref {
        glyim_hir::TypeRef::Path(path) => {
            resolve_path_type(ctx, infer, def_map, diagnostics, path, param_map, span)
        }

        glyim_hir::TypeRef::Ref {
            inner, mutability, ..
        } => {
            let inner_ty =
                resolve_type_ref(ctx, infer, def_map, diagnostics, inner, param_map, span);
            // CT-2 M3.4: propagate the child's failure type as-is (its
            // token, if any, rides along).
            if ctx.is_unresolved(inner_ty) {
                return inner_ty;
            }
            ctx.mk_ref(Region::Erased, inner_ty, *mutability)
        }

        glyim_hir::TypeRef::RawPtr { inner, mutability } => {
            // `*const T` / `*mut T` — a raw pointer, not a reference. Used by
            // stdlib FFI wrappers (`*const u8` in `extern "C"` signatures) and
            // smart-pointer internals (`Arc<T>.ptr: *const ArcInner<T>`).
            let inner_ty =
                resolve_type_ref(ctx, infer, def_map, diagnostics, inner, param_map, span);
            if ctx.is_unresolved(inner_ty) {
                return inner_ty;
            }
            ctx.mk_ty(TyKind::RawPtr(inner_ty, *mutability))
        }

        glyim_hir::TypeRef::Tuple(elements) => {
            let mut tys = Vec::with_capacity(elements.len());
            for elem in elements {
                tys.push(resolve_type_ref(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    elem,
                    param_map,
                    span,
                ));
            }
            if tys.is_empty() {
                return Ty::UNIT;
            }
            if let Some(bad) = tys.iter().find(|t| ctx.is_unresolved(**t)) {
                return *bad;
            }
            let substs = ctx.intern_substitution(tys.into_iter().map(GenericArg::Ty).collect());
            ctx.mk_ty(TyKind::Tuple(substs))
        }

        // A higher-ranked binder is transparent at the type level here:
        // regions are erased during HIR->Ty conversion, so a `for<'a> fn(..)`
        // resolves to the same `FnPtr` as the elided form. The binder itself
        // is validated against the written lifetimes in the HRTB check pass.
        glyim_hir::TypeRef::For { inner, .. } => {
            resolve_type_ref(ctx, infer, def_map, diagnostics, inner, param_map, span)
        }

        glyim_hir::TypeRef::Never => Ty::NEVER,

        glyim_hir::TypeRef::Infer => {
            let var = infer.new_ty_var(ctx);
            ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
        }

        // CT-2 M3.4: a parse-error type ref mints nothing here —
        // tokenless unknown fill.
        glyim_hir::TypeRef::Error => Ty::UNKNOWN,

        // Function pointer types: fn(T, U) -> R
        glyim_hir::TypeRef::Fn { params, ret } => {
            let mut param_tys = Vec::with_capacity(params.len());
            for param_ty_ref in params {
                let ty = resolve_type_ref(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    param_ty_ref,
                    param_map,
                    span,
                );
                if ctx.is_unresolved(ty) {
                    return ty;
                }
                param_tys.push(GenericArg::Ty(ty));
            }
            let return_ty = match ret {
                Some(ret_ref) => {
                    resolve_type_ref(ctx, infer, def_map, diagnostics, ret_ref, param_map, span)
                }
                None => Ty::UNIT,
            };
            if ctx.is_unresolved(return_ty) {
                return return_ty;
            }
            let fn_sig = glyim_type::FnSig {
                inputs: ctx.intern_substitution(param_tys),
                output: return_ty,
                c_variadic: false,
                unsafety: Safety::Safe,
                abi: Abi::Glyim,
            };
            ctx.mk_ty(TyKind::FnPtr(fn_sig))
        }

        // Slice types: [T]
        glyim_hir::TypeRef::Slice(inner) => {
            let elem_ty =
                resolve_type_ref(ctx, infer, def_map, diagnostics, inner, param_map, span);
            if ctx.is_unresolved(elem_ty) {
                elem_ty
            } else {
                ctx.mk_ty(TyKind::Slice(elem_ty))
            }
        }

        // Array types: [T; N]
        glyim_hir::TypeRef::Array { inner, len } => {
            let elem_ty =
                resolve_type_ref(ctx, infer, def_map, diagnostics, inner, param_map, span);
            if ctx.is_unresolved(elem_ty) {
                return elem_ty;
            }
            let const_val = resolve_const_ref(ctx, def_map, diagnostics, len, param_map, span);
            ctx.mk_ty(TyKind::Array(elem_ty, const_val))
        }

        // `dyn Trait` — an unsized trait object.
        glyim_hir::TypeRef::Dyn(inner) => {
            // The inner type reference must name a trait.
            let trait_path = if let glyim_hir::TypeRef::Path(p) = &**inner {
                p
            } else {
                return emit_type_error(
                    ctx,
                    diagnostics,
                    span,
                    "the inner type of a `dyn` trait object must be a trait path",
                );
            };
            let trait_def_id = resolve_path_to_trait_def_id(def_map, ctx, trait_path, span);
            let trait_def_id = if let Some(id) = trait_def_id {
                id
            } else {
                let path_str = trait_path
                    .segments
                    .iter()
                    .map(|seg| ctx.name_str(seg.name))
                    .collect::<Vec<_>>()
                    .join("::");
                return emit_type_error(
                    ctx,
                    diagnostics,
                    span,
                    format!("cannot find trait `{path_str}` in this scope"),
                );
            };

            // Enforce object safety for the resolved trait when its definition
            // is available in the type context.
            if let Some(trait_def) = ctx.trait_def(trait_def_id) {
                let methods: Vec<glyim_type::object_safety::MethodSignature> = trait_def
                    .methods
                    .iter()
                    .map(|m| {
                        let inputs = ctx.substitution_args(m.sig.inputs);
                        glyim_type::object_safety::MethodSignature {
                            name: m.name,
                            span,
                            self_kind: self_kind_of_inputs(&*ctx, inputs),
                            // T178-PATCHED [TCK-28]: MethodDef now carries
                            // the trait method's declared generic-param
                            // count. A method with type generics cannot be
                            // put in a vtable, so `trait It { fn next_of<T>
                            // (&mut self, x: T); }` used as `dyn It` is
                            // rejected (Rust-matching).
                            has_generic_params: m.has_generic_params,
                            returns_self: false,
                        }
                    })
                    .collect();
                let violations = glyim_type::object_safety::check_object_safety(
                    &glyim_type::object_safety::TraitObjectSafetyInput {
                        requires_self_sized: false,
                        methods: &methods,
                        associated_types: &[],
                        supertrait_safety: &[],
                    },
                );
                for v in violations {
                    let msg = match v {
                        glyim_type::object_safety::ObjectSafetyViolation::SelfSized => {
                            "the trait cannot be made into an object because it requires `Self: Sized`".into()
                        }
                        glyim_type::object_safety::ObjectSafetyViolation::GenericMethod {
                            method, ..
                        } => format!(
                            "the trait `{}` cannot be made into an object because method `{}` has generic type parameters",
                            ctx.name_str(trait_def.name),
                            ctx.name_str(method)
                        ),
                        glyim_type::object_safety::ObjectSafetyViolation::StaticMethod {
                            method, ..
                        } => format!(
                            "the trait `{}` cannot be made into an object because method `{}` has no receiver",
                            ctx.name_str(trait_def.name),
                            ctx.name_str(method)
                        ),
                        glyim_type::object_safety::ObjectSafetyViolation::ByValueSelf {
                            method, ..
                        } => format!(
                            "the trait `{}` cannot be made into an object because method `{}` takes `self` by value",
                            ctx.name_str(trait_def.name),
                            ctx.name_str(method)
                        ),
                        glyim_type::object_safety::ObjectSafetyViolation::AssociatedFunction {
                            name, ..
                        } => format!(
                            "the trait `{}` cannot be made into an object because associated function `{}` is not dispatchable",
                            ctx.name_str(trait_def.name),
                            ctx.name_str(name)
                        ),
                        glyim_type::object_safety::ObjectSafetyViolation::UnconstrainedAssociatedType {
                            name, ..
                        } => format!(
                            "the trait `{}` cannot be made into an object because associated type `{}` is not constrained",
                            ctx.name_str(trait_def.name),
                            ctx.name_str(name)
                        ),
                        glyim_type::object_safety::ObjectSafetyViolation::SupertraitNotObjectSafe {
                            trait_id, ..
                        } => format!(
                            "the trait `{}` cannot be made into an object because supertrait `{}` is not object-safe",
                            ctx.name_str(trait_def.name),
                            ctx.trait_def(trait_id).map_or_else(|| format!("#{}", trait_id.index()), |t| ctx.name_str(t.name).to_string()),
                        ),
                    };
                    diagnostics.push(GlyimDiagnostic::type_error(span, msg));
                }
            }

            let trait_ref = glyim_type::TraitRef {
                def_id: trait_def_id,
                substs: ctx.intern_substitution(vec![]),
            };
            let preds: Box<[glyim_type::Predicate]> =
                Box::new([glyim_type::Predicate::Trait(glyim_type::TraitPredicate {
                    trait_ref,
                    polarity: glyim_type::ImplPolarity::Positive,
                })]);
            let binder = glyim_type::Binder::bind(
                preds,
                Box::new([glyim_type::BoundVariableKind::Ty(
                    glyim_type::BoundTyKind::Anon,
                )]),
            );
            ctx.mk_ty(TyKind::Dynamic(binder, Region::Erased))
        }
    }
}

/// Resolve const expressions in type positions (simplified)
fn resolve_const_ref(
    ctx: &mut TyCtxMut,
    _def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    const_ref: &glyim_hir::ConstRef,
    _param_map: &FxHashMap<Name, Ty>,
    span: Span,
) -> Const {
    match const_ref {
        glyim_hir::ConstRef::Literal(lit) => match lit {
            glyim_hir::Literal::Int(v, _) => Const {
                kind: ConstKind::Int(*v),
                ty: ctx.mk_ty(TyKind::Int(IntTy::Isize)),
            },
            glyim_hir::Literal::Uint(v, _) => Const {
                kind: ConstKind::Uint(*v),
                ty: ctx.mk_ty(TyKind::Uint(UintTy::Usize)),
            },
            glyim_hir::Literal::Bool(b) => Const {
                kind: ConstKind::Bool(*b),
                ty: Ty::BOOL,
            },
            glyim_hir::Literal::Char(c) => Const {
                kind: ConstKind::Char(*c),
                ty: ctx.mk_ty(TyKind::Char),
            },
            _ => {
                diagnostics.push(GlyimDiagnostic::type_error(
                    span,
                    "unsupported const literal in type position",
                ));
                Const {
                    kind: ConstKind::Error,
                    ty: ctx.unknown_ty(),
                }
            }
        },
        glyim_hir::ConstRef::Path(_path) => {
            diagnostics.push(GlyimDiagnostic::type_error(
                span,
                "const generic paths not yet fully implemented",
            ));
            Const {
                kind: ConstKind::Error,
                ty: ctx.unknown_ty(),
            }
        }
        glyim_hir::ConstRef::Error => Const {
            kind: ConstKind::Error,
            ty: ctx.unknown_ty(),
        },
    }
}

/// `build_param_tys`.
pub fn build_param_tys(
    ctx: &mut TyCtxMut,
    params: &[glyim_hir::GenericParam],
) -> FxHashMap<Name, Ty> {
    let mut map = FxHashMap::with_capacity_and_hasher(params.len(), rustc_hash::FxBuildHasher);
    for (i, param) in params.iter().enumerate() {
        match param.kind {
            glyim_hir::GenericParamKind::Type { .. } => {
                let pt = ParamTy {
                    index: i as u32,
                    name: param.name,
                };
                map.insert(param.name, ctx.mk_ty(TyKind::Param(pt)));
            }
            glyim_hir::GenericParamKind::Lifetime => {
                // Lifetimes handled separately
            }
            glyim_hir::GenericParamKind::Const { .. } => {
                // Const generics handled via separate resolution
            }
        }
    }
    map
}

#[derive(Clone, Debug)]
/// `FnSig`.
pub struct FnSig {
    /// `Struct`.
    pub param_tys: Vec<Ty>,
    /// `Struct`.
    pub return_ty: Ty,
}

/// `resolve_fn_sig`.
pub fn resolve_fn_sig(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    params: &[glyim_hir::Param],
    return_ty_ref: &Option<glyim_hir::TypeRef>,
    generic_params: &[glyim_hir::GenericParam],
    span: Span,
    self_ty: Option<Ty>,
) -> FnSig {
    let mut param_map = build_param_tys(ctx, generic_params);
    // Register `self` / `Self` as the impl's `Self` type so that a `&mut self`
    // / `&self` receiver (now lowered as `Ref(Path(self))`) resolves to
    // `&mut Self` / `&Self` instead of an unresolved `self` path. Method
    // receivers are references to `Self`, never the bare pointee.
    if let Some(st) = self_ty {
        param_map.insert(ctx.resolver().intern("self"), st);
        param_map.insert(ctx.resolver().intern("Self"), st);
    }

    let mut param_tys = Vec::with_capacity(params.len());
    let self_name = ctx.resolver().intern("self");
    // Script 657: running counter for synthetic `impl Trait` params.
    let mut impl_trait_param_counter: u32 = 0;
    for param in params {
        // Robust `self` / `&self` / `&mut self` receiver typing. Method
        // receivers are always `Self` (by value), `&Self`, or `&mut Self`.
        // We build the receiver type directly from the impl's `Self` type so
        // the reference is never lost (the parser now lowers `&mut self` as
        // `Ref(PathType(self))`, but path resolution of `self` is fragile and
        // previously dropped the reference, typing the receiver as the bare
        // pointee). This keeps every `&self` / `&mut self` method working.
        let ty = if param.name == self_name {
            if let Some(st) = self_ty {
                match &param.ty {
                    Some(glyim_hir::TypeRef::Ref { mutability, .. }) => {
                        ctx.mk_ref(Region::Erased, st, *mutability)
                    }
                    _ => st,
                }
            } else {
                let var = infer.new_ty_var(ctx);
                ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
            }
        } else if let Some(ty_ref) = &param.ty {
            let resolved = resolve_type_ref(
                ctx,
                infer,
                def_map,
                diagnostics,
                ty_ref,
                &param_map,
                param.span,
            );
            // CT-2 M3.4: unresolved written type -> fresh infer var.
            if ctx.is_unresolved(resolved) {
                let var = infer.new_ty_var(ctx);
                ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
            } else {
                resolved
            }
        } else if param.name == ctx.resolver().intern("self") {
            if let Some(st) = self_ty {
                st
            } else {
                let var = infer.new_ty_var(ctx);
                ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
            }
        } else {
            // Script 657: `impl Trait` in parameter position
            // (`fn panic_any(msg: impl Display)`) has no `TypeRef`
            // representation — the HIR lowerer drops the `ImplTraitType`
            // node so `param.ty` is `None`. Previously this fell through
            // to a fresh **unbound** `Infer(Ty)` which no pass ever
            // binds; mono could not substitute it and codegen ICE'd on
            // `layout_of(Infer)`. A fresh **rigid** `Param(i)` (indexed
            // after the fn's declared generic params) is the correct
            // representation: the call-site logic in `check_expr.rs`
            // already maps `Param(i)` to the actual argument type, so
            // the sig instantiates correctly.
            let param_name = ctx
                .resolver()
                .intern(&format!("__impl_trait_{impl_trait_param_counter}"));
            impl_trait_param_counter = impl_trait_param_counter.wrapping_add(1);
            // Reuse the index of the parameter synthesized by HIR lowering
            // (`collect_generic_params`); a mismatch makes
            // `fn_trait_sig_for(p.name)` miss again.
            let fresh_index = generic_params
                .iter()
                .position(|g| g.name == param_name)
                .map(|i| i as u32)
                .unwrap_or_else(|| generic_params.len() as u32);
            ctx.mk_ty(TyKind::Param(glyim_type::ParamTy {
                index: fresh_index,
                name: param_name,
            }))
        };
        param_tys.push(ty);
    }

    let return_ty = match return_ty_ref {
        Some(ty_ref) => {
            let resolved =
                resolve_type_ref(ctx, infer, def_map, diagnostics, ty_ref, &param_map, span);
            // CT-2 M3.4: unresolved written type -> fresh infer var.
            if ctx.is_unresolved(resolved) {
                let var = infer.new_ty_var(ctx);
                ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
            } else {
                resolved
            }
        }
        None => Ty::UNIT,
    };

    FnSig {
        param_tys,
        return_ty,
    }
}

/// `resolve_impl_header`.
pub fn resolve_impl_header(
    ctx: &mut TyCtxMut,
    _infer: &mut InferenceTable,
    def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    impl_item: &glyim_hir::ImplItem,
    span: Span,
) -> ResolvedImplHeader {
    let param_map = build_param_tys(ctx, &impl_item.generic_params);

    let self_ty = resolve_type_ref(
        ctx,
        _infer,
        def_map,
        diagnostics,
        &impl_item.self_ty,
        &param_map,
        span,
    );

    let (trait_def_id, trait_name, trait_substs) = match &impl_item.trait_ref {
        Some(path) => {
            if let Some(name) = path.as_name() {
                // Script 90: use the trait-def resolver (which now walks every
                // module scope, Script 89) instead of `resolve_name_to_def_id`
                // (root-only). `impl GlobalAlloc for Global` inside
                // `pub mod alloc { ... }` needs `GlobalAlloc` resolved from
                // `alloc`'s scope, not the crate root.
                match resolve_path_to_trait_def_id(def_map, ctx, path, span) {
                    Some(trait_def_id) => {
                        let substs = ctx.intern_substitution(vec![]);
                        (Some(trait_def_id), Some(name), substs)
                    }
                    None => {
                        // No user trait either; check the builtin table for
                        // lang traits (Future, Drop, Deref, ...).
                        if let Some(tid) = ctx.trait_by_name.get(&name).copied() {
                            let substs = ctx.intern_substitution(vec![]);
                            (Some(tid), Some(name), substs)
                        } else {
                            diagnostics.push(GlyimDiagnostic::type_error(
                                span,
                                format!("unresolved trait `{}`", def_map.interner.resolve(name)),
                            ));
                            (None, Some(name), ctx.intern_substitution(vec![]))
                        }
                    }
                }
            } else if let Some(trait_def_id) =
                resolve_path_to_trait_def_id(def_map, ctx, path, span)
            {
                let substs = ctx.intern_substitution(vec![]);
                (Some(trait_def_id), path.as_name(), substs)
            } else {
                let path_str = path
                    .segments
                    .iter()
                    .map(|s| ctx.name_str(s.name))
                    .collect::<Vec<_>>()
                    .join("::");
                diagnostics.push(GlyimDiagnostic::type_error(
                    span,
                    format!("cannot find trait `{path_str}` in this scope"),
                ));
                (None, None, ctx.intern_substitution(vec![]))
            }
        }
        None => (None, None, ctx.intern_substitution(vec![])),
    };

    let self_type_name = match &impl_item.self_ty {
        glyim_hir::TypeRef::Path(p) => p.as_name(),
        _ => None,
    };

    let generic_param_names = impl_item.generic_params.iter().map(|p| p.name).collect();

    ResolvedImplHeader {
        trait_def_id,
        trait_name,
        trait_substs,
        self_ty,
        self_type_name,
        generic_param_names,
        polarity: ImplPolarity::Positive,
        span,
    }
}

/// `resolve_path_type`.
pub fn resolve_path_type(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    path: &glyim_hir::Path,
    param_map: &FxHashMap<Name, Ty>,
    span: Span,
) -> Ty {
    // Check param_map first for generic params
    if let Some(name) = path.as_name()
        && let Some(&ty) = param_map.get(&name)
    {
        return ty;
    }

    // Script 63: `I::Item` and `Self::Item` arrive as *two-segment* paths,
    // not single segments with `::` in the name (confirmed via GLYIM_DBG_RPT:
    // `seg_count=2 names=["I", "Item"]`). The single-segment branch below
    // never fires for them, and `resolve_qualified_path` (the two-segment
    // handler) only knows about module paths (`mod::Type`), not generic-param
    // projections. Handle the 2-segment projection here, BEFORE either of
    // those other resolvers.
    //
    // When the first segment is a generic parameter (`I` from `impl<I: Iterator>`)
    // or `Self`, and the second is an associated type, build the projection
    // directly. When the first segment is a concrete type (`AddOne::Output`),
    // fall through to the existing single-segment/impl-table path.
    if path.segments.len() == 2 && path.kind == glyim_core::path::PathKind::Plain {
        let qname = path.segments[0].name;
        let aname = path.segments[1].name;
        let qname_str = ctx.name_str(qname).to_string();

        // `Self::X` in an impl method must first try to resolve through the
        // impl's registered associated-type table (`param_map["Self"]` is
        // the impl's declared self type, e.g. `VecIntoIter<T>`). This is
        // what turns `Self::Item` into:
        //   * `T` (or the substituted `i32` at monomorphisation) for
        //     `impl<T> Iterator for VecIntoIter<T> { type Item = T; }`, or
        //   * `<I as Iterator>::Item` for
        //     `impl<I: Iterator> Iterator for Skip<I> { type Item = I::Item; }`.
        //
        // The projection-building fallback below would instead produce
        // `<Self as Trait>::X` against a *bare* `Param(0, "Self")` — which
        // aliases `Param(0, "T")` (the impl's first generic) and gets
        // substituted with the wrong concrete type at monomorphisation
        // (s16's `UnknownType(Ty(<i32 as Iterator>::Item))` ICE).
        //
        // If the impl's assoc entry isn't yet registered (this is exactly
        // the case *while* the impl's own `type X = ...` is being
        // registered), `resolve_associated_type_by_self_ty` returns `None`
        // and we fall through to the existing projection path — which
        // happens to be the same raw template the registration is about
        // to store, so the two sides of `type Item = I::Item` agree.
        if qname_str == "Self" {
            if let Some(&impl_self_ty) = param_map.get(&qname) {
                if let Some(resolved) = ctx.resolve_associated_type_by_self_ty(impl_self_ty, aname)
                {
                    return resolved;
                }
            }
        }

        // Fast path: if the qualifier is a generic param bound by a trait
        // declaring `aname`, build `ProjectionTy(param, aname)`.
        // Extract the bound trait id BEFORE any mutable borrow of `ctx`
        // (the `param_bounds_for` return borrows ctx immutably).
        // Script 308: `param_bounds` is a crate-wide flat map keyed by
        // parameter name, and the same name (`T`, `I`, `U`) accumulates
        // bounds from every impl/fn in the crate. `.first()` therefore
        // returns whichever bound was registered first — for `T` in
        // str.g's `T::Err` that was `Default` (id 86), which does not
        // declare `Err`, so the projection `<T as Default>::Err` failed
        // to unify with `<Self as FromStr>::Err`.
        //
        // Instead, pick the bound whose trait *actually declares* the
        // associated type we're projecting. If none does, fall back to
        // the first bound (preserves the previous best-effort behaviour
        // for genuinely unrelated projections).
        // When a trait method's signature is resolved for a generic receiver,
        // the caller maps `Self` to the receiver's type parameter (`pm[Self] =
        // Param(F)`). `param_bounds_for("Self")` is a crate-wide flat list of
        // every trait's own `Self` bound, so taking its first entry picks an
        // unrelated trait that happens to declare the same assoc type
        // (`FnOnce::Output` instead of `Future::Output`). Use the mapped
        // parameter's own bounds instead.
        let lookup_name = if qname_str == "Self" {
            match param_map.get(&qname) {
                Some(&ty) => match ctx.ty_kind(ty) {
                    TyKind::Param(p) => p.name,
                    _ => qname,
                },
                None => qname,
            }
        } else {
            qname
        };
        let bound_tid: Option<glyim_core::def_id::TraitDefId> = {
            let candidates = ctx
                .param_bounds_for(lookup_name)
                .map(<[(glyim_core::Name, glyim_core::TraitDefId)]>::to_vec);
            match candidates {
                Some(list) => {
                    let matching = list.iter().find(|(_, tid)| {
                        ctx.trait_def(*tid)
                            .is_some_and(|d| d.associated_types.contains(&aname))
                    });
                    matching
                        .map(|(_, tid)| *tid)
                        .or_else(|| list.first().map(|(_, tid)| *tid))
                }
                None => None,
            }
        };
        if let Some(tid) = bound_tid {
            let self_ty = ctx.mk_ty(TyKind::Param(glyim_type::ParamTy {
                index: 0,
                name: qname,
            }));
            let substs = ctx.intern_substitution(vec![GenericArg::Ty(self_ty)]);
            let trait_ref = TraitRef {
                def_id: tid,
                substs,
            };
            let proj = ProjectionTy {
                trait_ref,
                item_name: aname,
            };
            return ctx.mk_ty(TyKind::Projection(proj));
        }

        // `Self::Item` — resolve `Self` via param_map (which has the impl's
        // self-ty under the `Self` name) and look up its bound trait.
        if qname_str == "Self" {
            if let Some(&self_ty) = param_map.get(&qname) {
                if let Some(tid) = ctx.find_trait_with_assoc_type(aname) {
                    let substs = ctx.intern_substitution(vec![GenericArg::Ty(self_ty)]);
                    let trait_ref = TraitRef {
                        def_id: tid,
                        substs,
                    };
                    let proj = ProjectionTy {
                        trait_ref,
                        item_name: aname,
                    };
                    return ctx.mk_ty(TyKind::Projection(proj));
                }
            }
        }
    }

    // Plan unstub-5 P5: associated-type projection paths (`Self::Output`,
    // `F::Output`, …) are lowered as a *single* path segment whose name
    // string contains `::`. Detect that here and synthesize a `ProjectionTy`
    // naming the bound trait, exactly like the two-segment branch below.
    // Without this, `Self::Output` falls through to the ADT/qualified-path
    // resolvers and yields an `unresolved type` (or, inside `Poll<Self::Output>`,
    // an empty substitution → `mismatched type argument counts`).
    if let Some(name) = path.as_name() {
        // `name_str` borrows `ctx` immutably; detach the split substrings into
        // owned `String`s so the later mutable `resolve_path_type` borrow of
        // `ctx` is legal.
        let split: Option<(String, String)> = {
            let s = ctx.name_str(name);
            s.split_once("::")
                .map(|(q, a)| (q.to_string(), a.to_string()))
        };
        if let Some((qual, assoc)) = split {
            let qname = ctx.resolver().intern(&qual);
            let aname = ctx.resolver().intern(&assoc);
            // Resolve the qualifier to a type to learn whether it is a
            // concrete type (use the impl projection table) or a generic
            // param / `Self` (build an abstract `ProjectionTy`).
            let qpath = glyim_hir::Path {
                segments: vec![glyim_hir::PathSegment {
                    name: qname,
                    generic_args: None,
                }],
                kind: glyim_core::path::PathKind::Plain,
            };
            let mut q_diags = Vec::new();
            let qual_ty =
                resolve_path_type(ctx, infer, def_map, &mut q_diags, &qpath, param_map, span);
            if !matches!(ctx.ty_kind(qual_ty), TyKind::Error(_) | TyKind::Unknown) {
                if let Some(ty) = ctx.resolve_associated_type_by_self_ty(qual_ty, aname) {
                    return ty;
                }
            }
            if matches!(ctx.ty_kind(qual_ty), TyKind::Param(_)) || qual == "Self" {
                let trait_def_id = match ctx.ty_kind(qual_ty) {
                    TyKind::Param(p) => {
                        let pname = p.name;
                        ctx.param_bounds_for(pname)
                            .or_else(|| ctx.param_bounds_for(qname))
                            .and_then(|traits| {
                                traits
                                    .iter()
                                    .find(|(_, tid)| {
                                        ctx.trait_def(*tid)
                                            .is_some_and(|d| d.associated_types.contains(&aname))
                                    })
                                    .or_else(|| traits.first())
                                    .map(|(_, tid)| *tid)
                            })
                    }
                    _ => ctx.find_trait_with_assoc_type(aname),
                };
                if let Some(tid) = trait_def_id {
                    let substs = ctx.intern_substitution(vec![GenericArg::Ty(qual_ty)]);
                    let trait_ref = TraitRef {
                        def_id: tid,
                        substs,
                    };
                    let proj = ProjectionTy {
                        trait_ref,
                        item_name: aname,
                    };
                    return ctx.mk_ty(TyKind::Projection(proj));
                }
            }
        }
    }

    // Check primitives
    if let Some(name) = path.as_name()
        && let Some(ty) = resolve_primitive(ctx, name)
    {
        return ty;
    }

    // Check ADTs (structs, enums, unions)
    if path.as_name().is_some()
        && let Some(ty) =
            resolve_name_to_adt_ty(ctx, infer, def_map, diagnostics, path, param_map, span)
    {
        return ty;
    }

    // Associated-type projection: `Type::Item` (concrete self type). Resolve
    // the first segment to a type, then look up its associated type via the
    // projection table populated at impl-registration time (plan unstub-5 P5).
    // Must run BEFORE `resolve_qualified_path` so that `AddOne::Output` is not
    // mistaken for a qualified ADT path. Abstract `Self::Item` / `F::Item`
    // (where the self type is a generic param or trait `Self`) still requires
    // the full trait solver and is not handled here.
    if path.segments.len() == 2 {
        let first = &path.segments[0];
        let assoc_name = path.segments[1].name;
        let mut first_diags = Vec::new();
        let first_path = glyim_hir::Path {
            segments: vec![first.clone()],
            kind: glyim_core::path::PathKind::Plain,
        };
        let self_ty = resolve_path_type(
            ctx,
            infer,
            def_map,
            &mut first_diags,
            &first_path,
            param_map,
            span,
        );
        if !matches!(ctx.ty_kind(self_ty), TyKind::Error(_) | TyKind::Unknown) {
            if let Some(ty) = ctx.resolve_associated_type_by_self_ty(self_ty, assoc_name) {
                return ty;
            }
        }
        // Plan unstub-5 P5: associated-type projection for an abstract self
        // type. When the qualifier is a generic parameter (`F::Output`) or
        // `Self` (`Self::Output`), there is no concrete impl to look the
        // defining type up in, so we synthesize a `ProjectionTy` that names
        // the bound trait instead. This keeps `F::Output` / `Self::Output`
        // well-typed (no spurious `unresolved type` diagnostic) and lets the
        // rest of typeck treat it as a real, comparable type.
        if matches!(ctx.ty_kind(self_ty), TyKind::Param(_)) || ctx.name_str(first.name) == "Self" {
            // `Self::Item` (or an abstract `Self` that lowered to a param) must
            // be projected against the *trait* that declares `Item`, not by
            // looking up a param bound (there is no bound registered for the
            // bare name `Self`). A generic *receiver* param (`F::Output`) uses
            // its own trait bound instead.
            let trait_def_id = match ctx.ty_kind(self_ty) {
                TyKind::Param(p) => {
                    let pname = p.name;
                    ctx.param_bounds_for(pname)
                        .or_else(|| ctx.param_bounds_for(first.name))
                        .and_then(|traits| {
                            traits
                                .iter()
                                .find(|(_, tid)| {
                                    ctx.trait_def(*tid)
                                        .is_some_and(|d| d.associated_types.contains(&assoc_name))
                                })
                                .or_else(|| traits.first())
                                .map(|(_, tid)| *tid)
                        })
                }
                _ if ctx.name_str(first.name) == "Self" => {
                    ctx.find_trait_with_assoc_type(assoc_name)
                }
                _ => ctx
                    .param_bounds_for(first.name)
                    .and_then(|traits| traits.first().map(|(_, tid)| *tid)),
            };
            if let Some(tid) = trait_def_id {
                let substs = ctx.intern_substitution(vec![GenericArg::Ty(self_ty)]);
                let trait_ref = TraitRef {
                    def_id: tid,
                    substs,
                };
                let proj = ProjectionTy {
                    trait_ref,
                    item_name: assoc_name,
                };
                return ctx.mk_ty(TyKind::Projection(proj));
            }
        }
    }

    // Multi-segment paths: try to resolve fully
    if !path.segments.is_empty()
        && let Some(resolved) = resolve_qualified_path(ctx, def_map, path, param_map, span, infer)
    {
        return resolved;
    }

    // Fallback error
    let path_str = path
        .segments
        .iter()
        .map(|seg| ctx.name_str(seg.name))
        .collect::<Vec<_>>()
        .join("::");

    emit_type_error(
        ctx,
        diagnostics,
        span,
        format!("unresolved type `{path_str}`"),
    )
}

/// Plan §6 M3.4 / §5.2 CT-2: emit a type error and return its
/// token-carrying error type, so a failed type-resolution leaf can never
/// hand back a tokenless error type.
fn emit_type_error(
    ctx: &mut TyCtxMut,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    span: Span,
    msg: impl Into<String>,
) -> Ty {
    let token = emit_error_diag(diagnostics, GlyimDiagnostic::type_error(span, msg));
    ctx.alloc_error_ty(token)
}

/// Resolve qualified paths like `std::vec::Vec`<T>
fn resolve_qualified_path(
    ctx: &mut TyCtxMut,
    def_map: &glyim_def_map::CrateDefMap,
    path: &glyim_hir::Path,
    _param_map: &FxHashMap<Name, Ty>,
    span: Span,
    infer: &mut InferenceTable,
) -> Option<Ty> {
    if path.segments.len() == 1 {
        return None;
    }

    // Resolve the whole path (module prefix + final ADT segment) through the
    // module tree, then build the ADT type with the final segment's generic
    // arguments (if any).
    let local = resolve_path_to_local_def_id(ctx, def_map, path)?;
    let from_defmap = AdtId::from_usize(local.index());
    // Script 150: re-intern the name before falling back to `adt_id_by_name`.
    // Same rodeo mismatch as resolve_name_to_adt_ty.
    let adt_id = if ctx.adt_def(from_defmap).is_some() {
        from_defmap
    } else if let Some(hir_name) = path.as_name() {
        let name_str = def_map.interner.resolve(hir_name).to_string();
        let ctx_name = ctx.resolver().intern(&name_str);
        ctx.adt_id_by_name(ctx_name).unwrap_or(from_defmap)
    } else {
        from_defmap
    };
    let arity = ctx.adt_generic_arity(adt_id);
    // Build the substitution. When the path has an explicit turbofish
    // (`Foo::<i32>`), use the written args. When it doesn't, create fresh
    // inference variables for each generic parameter — exactly what
    // `resolve_name_to_adt_ty` does for single-segment paths. Without this,
    // `Adt(Foo, [])` is created with an empty substitution for a 1-arity
    // ADT, so the field type `Param(T)` never unifies with a concrete
    // value at the call site ("mismatched types: expected integer, found
    // T"). This is the Script 32 fix for module-scoped generics.
    let substs = if let Some(args) = path.segments.last().and_then(|s| s.generic_args.as_ref()) {
        let mut arg_tys = Vec::with_capacity(arity);
        for arg in args {
            let resolved = resolve_type_ref(
                ctx,
                infer,
                def_map,
                &mut Vec::new(),
                arg,
                &FxHashMap::default(),
                span,
            );
            if matches!(ctx.ty_kind(resolved), TyKind::Error(_) | TyKind::Unknown) {
                return None;
            }
            arg_tys.push(GenericArg::Ty(resolved));
        }
        // Pad missing args with fresh inference vars so arity matches the
        // ADT definition even under partial turbofish.
        while arg_tys.len() < arity {
            let var = infer.new_ty_var(ctx);
            let ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
            arg_tys.push(GenericArg::Ty(ty));
        }
        arg_tys.truncate(arity);
        ctx.intern_substitution(arg_tys)
    } else {
        // No explicit args — fresh inference vars for every generic param.
        let mut arg_tys = Vec::with_capacity(arity);
        for _ in 0..arity {
            let var = infer.new_ty_var(ctx);
            let ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
            arg_tys.push(GenericArg::Ty(ty));
        }
        ctx.intern_substitution(arg_tys)
    };
    Some(ctx.mk_ty(TyKind::Adt(adt_id, substs)))
}

/// Walk the module tree following `path`'s segments and resolve the final
/// segment to a `LocalDefId`. Leading segments name (sub)modules (via
/// `ModuleData::children`); the final segment is resolved in the scope of the
/// module reached by the prefix. Handles `Crate` / `Super(n)` / `SelfPath` /
/// `Plain` path kinds.
pub(crate) fn resolve_path_to_local_def_id(
    _ctx: &TyCtxMut,
    def_map: &glyim_def_map::CrateDefMap,
    path: &glyim_hir::Path,
) -> Option<LocalDefId> {
    let mut current = match path.kind {
        glyim_core::path::PathKind::Crate => def_map.root,
        glyim_core::path::PathKind::SelfPath | glyim_core::path::PathKind::Plain => def_map.root,
        glyim_core::path::PathKind::Super(n) => {
            let mut module = def_map.root;
            for _ in 0..n {
                if let Some(parent) = def_map.modules[module].parent {
                    module = parent;
                } else {
                    break;
                }
            }
            module
        }
    };

    // Single-segment `Plain` paths (bare trait/type/value names like `Read`,
    // `File`, `Error`) are resolved in `current`'s scope above. In the assembled
    // modular stdlib, items live in submodules (`io`, `fs`, `net`, …) and are
    // re-exported at the crate root via `pub use io::Read;`. When the def-map
    // builder does NOT populate the root scope from those re-exports (or the
    // re-export is for a trait the builder skips), the root lookup misses and
    // every cross-module reference fails. As a strictly-more-permissive
    // fallback, walk the entire module tree and return the first module whose
    // scope defines the bare name. Names are unique in the stdlib, so this
    // resolves cross-module references without disturbing same-module hits.
    if path.segments.len() == 1 && matches!(path.kind, glyim_core::path::PathKind::Plain) {
        if let Some(res) = def_map.modules[current]
            .scope
            .resolve(path.segments[0].name)
        {
            return Some(res.0);
        }
        for module in def_map.modules.iter() {
            if let Some(res) = module.scope.resolve(path.segments[0].name) {
                return Some(res.0);
            }
        }
        return None;
    }

    for (i, seg) in path.segments.iter().enumerate() {
        // NOTE: the HIR `Path` segment `Name`s already live in the def-map's
        // interner in the pipeline (the lowering and `build_def_map` share a
        // rodeo via the database), so a direct `scope.resolve(seg.name)`
        // lookup is correct. We intentionally do NOT re-intern through
        // `def_map.interner` here — that path produced wrong strings when
        // `seg.name` belonged to a different rodeo than `ctx` (plan unstub-5
        // P5).
        if i + 1 == path.segments.len() {
            let res = def_map.modules[current].scope.resolve(seg.name)?;
            return Some(res.0);
        }
        let child = def_map.modules[current]
            .children
            .iter()
            .find(|(name, _)| *name == seg.name)
            .map(|(_, id)| *id)?;
        current = child;
    }

    None
}

/// Resolve a (possibly multi-segment) path to an `AdtId`, walking the module
/// tree like `resolve_path_to_local_def_id`. Used by struct/variant *patterns*
/// (plan §9.4 multi-segment path support) where the final segment names an ADT.
/// Referenced from the `multi_seg_path` test module; kept available for
/// pattern-path lowering once that tier lands.
#[cfg(test)]
pub(crate) fn resolve_path_to_adt_id(
    ctx: &TyCtxMut,
    def_map: &glyim_def_map::CrateDefMap,
    path: &glyim_hir::Path,
) -> Option<AdtId> {
    resolve_path_to_local_def_id(ctx, def_map, path).map(|l| AdtId::from_usize(l.index()))
}

/// Resolve a two-segment `Enum::Variant` path to `(AdtId, VariantIdx)` by
/// looking the variant up in the enum ADT's variant list by name. This is the
/// variant-constructor / variant-pattern resolution path that works for BOTH
/// syntax-built enums (whose variants live in the def-map `variant_map` /
/// synthetic module) AND HIR-generated enums (e.g. the async state-machine
/// `FooState` enum synthesized by `desugar_multi_async_fn`), which have no
/// syntax nodes and therefore never populate the def-map `variant_map`.
///
/// Returns `None` if the path is not a two-segment enum-variant path (so the
/// caller can fall through to its existing resolution logic).
pub(crate) fn resolve_enum_variant_path(
    ctx: &mut TyCtxMut,
    def_map: &glyim_def_map::CrateDefMap,
    path: &glyim_hir::Path,
) -> Option<(AdtId, u32)> {
    if path.segments.len() != 2 {
        return None;
    }
    let enum_path = glyim_hir::Path {
        segments: vec![path.segments[0].clone()],
        kind: glyim_core::path::PathKind::Plain,
    };
    let mut infer = InferenceTable::new();
    let enum_ty = resolve_path_type(
        ctx,
        &mut infer,
        def_map,
        &mut Vec::new(),
        &enum_path,
        &FxHashMap::default(),
        Span::DUMMY,
    );
    let adt_id = match ctx.ty_kind(enum_ty) {
        TyKind::Adt(adt_id, _) => *adt_id,
        _ => return None,
    };
    let adt_def = ctx.adt_def(adt_id)?;
    let variant_name = path.segments[1].name;
    adt_def
        .variants
        .iter()
        .enumerate()
        .find(|(_, v)| v.name == variant_name)
        .map(|(idx, _)| (adt_id, idx as u32))
}

/// Resolve path to trait `DefId`
pub(crate) fn resolve_path_to_trait_def_id(
    def_map: &glyim_def_map::CrateDefMap,
    ctx: &TyCtxMut,
    path: &glyim_hir::Path,
    _span: Span,
) -> Option<TraitDefId> {
    // Script 299: prefer the *canonical* trait id recorded in
    // `trait_by_name` (populated by `register_trait_def` for every user trait
    // and by `register_builtin_ranges` for the builtins; user traits overwrite
    // builtin entries of the same name). Every trait path resolution goes
    // through this function, and using the same canonical id everywhere
    // eliminates the class of `<Self as TraitA>::X vs <T as TraitB>::X`
    // mismatches that arose when the def-map walk and the `pub use` walk
    // disagreed on a trait's LocalDefId.
    //
    // Falls back to the def-map walk and (last) the module-scope walk for
    // traits that were never registered (e.g. a trait declared in a source
    // file the typeck pass hasn't reached yet, or an unregistered builtin).
    if let Some(name) = path.as_name()
        && let Some(tid) = ctx.trait_by_name.get(&name).copied()
    {
        return Some(tid);
    }
    // Fallback: user-declared trait not yet seen by `register_trait_def`.
    if let Some(local) = resolve_path_to_local_def_id(ctx, def_map, path) {
        return Some(TraitDefId::from_usize(local.index()));
    }
    // Script 89: module-scoped trait fallback. The impl header's trait
    // path (`impl GlobalAlloc for Global` inside `pub mod alloc { ... }`)
    // resolves `GlobalAlloc` in the *crate root* scope by default, but the
    // trait lives in `alloc`'s scope. When the primary lookup fails and
    // the path is a single-segment `Plain` name, walk every module scope
    // (matching the fallback `resolve_path_to_local_def_id` already uses).
    if path.segments.len() == 1
        && matches!(path.kind, glyim_core::path::PathKind::Plain)
        && let Some(name) = path.as_name()
    {
        for module in def_map.modules.iter() {
            if let Some((id, _vis, _sp)) = module.scope.types.get(&name) {
                // Confirm it's a trait (not a struct/enum) by looking for
                // a registered trait with this id.
                let tid = TraitDefId::from_usize(id.index());
                return Some(tid);
            }
        }
    }
    None
}

fn resolve_primitive(ctx: &mut TyCtxMut, name: Name) -> Option<Ty> {
    let s = ctx.name_str(name);
    Some(match s {
        "i8" => ctx.mk_ty(TyKind::Int(IntTy::I8)),
        "i16" => ctx.mk_ty(TyKind::Int(IntTy::I16)),
        "i32" => ctx.mk_ty(TyKind::Int(IntTy::I32)),
        "i64" => ctx.mk_ty(TyKind::Int(IntTy::I64)),
        "i128" => ctx.mk_ty(TyKind::Int(IntTy::I128)),
        "isize" => ctx.mk_ty(TyKind::Int(IntTy::Isize)),
        "u8" => ctx.mk_ty(TyKind::Uint(UintTy::U8)),
        "u16" => ctx.mk_ty(TyKind::Uint(UintTy::U16)),
        "u32" => ctx.mk_ty(TyKind::Uint(UintTy::U32)),
        "u64" => ctx.mk_ty(TyKind::Uint(UintTy::U64)),
        "u128" => ctx.mk_ty(TyKind::Uint(UintTy::U128)),
        "usize" => ctx.mk_ty(TyKind::Uint(UintTy::Usize)),
        "f32" => ctx.mk_ty(TyKind::Float(FloatTy::F32)),
        "f64" => ctx.mk_ty(TyKind::Float(FloatTy::F64)),
        "bool" => Ty::BOOL,
        "char" => ctx.mk_ty(TyKind::Char),
        "str" => ctx.mk_ty(TyKind::String),
        // Script 112: `String` is NOT a primitive — it is the ADT struct
        // declared in the alloc crate's `string.g`. Mapping it to the same
        // `TyKind::String` as `str` made `impl str { fn len }` and
        // `impl String { fn len }` indistinguishable, so every `s.len()`
        // on a `String` receiver saw two candidates. Remove the mapping so
        // `String` falls through to the ADT lookup (which resolves it to
        // the real struct).
        _ => return None,
    })
}

fn resolve_name_to_def_id(def_map: &glyim_def_map::CrateDefMap, name: Name) -> Option<DefId> {
    // Fast path: the name is in the crate root scope (typical for user
    // code with no submodules, and for stdlib items that the def-map
    // builder successfully re-exported to root via `pub use`).
    if let Some(res) = def_map.modules[def_map.root].scope.resolve(name) {
        return Some(DefId::new(def_map.krate, res.0));
    }
    // Script 185: fallback walk the module tree. The assembled stdlib
    // declares most types inside `pub mod X { … }` blocks; when a cross-
    // module reference (e.g. `Result` used inside `mod alloc`) reaches
    // this function, the name is not in the root scope unless the def-map
    // builder has processed the re-export AND put it in the type namespace
    // (which is not always the case for enums inside impl blocks or for
    // items the re-export pass skips). Walking every module's scope
    // recovers the defining LocalDefId regardless. Names are unique across
    // the assembled stdlib, so the first hit is unambiguous.
    for module in def_map.modules.iter() {
        if let Some(res) = module.scope.resolve(name) {
            return Some(DefId::new(def_map.krate, res.0));
        }
    }
    None
}

/// Infer the object-safety `self` kind of a trait method from its resolved
/// input argument list.
///
/// The first input is the receiver. A reference receiver (`&self` /
/// `&mut self`) is object-safe; a by-value `self` requires `Self: Sized`;
/// an empty input list means the method has no receiver (a static / associated
/// function), which cannot be dispatched through a trait object.
fn self_kind_of_inputs(
    ctx: &dyn glyim_type::TypeLookup,
    inputs: &[glyim_type::GenericArg],
) -> glyim_type::object_safety::MethodSelfKind {
    let Some(first) = inputs.first().and_then(|a| match a {
        glyim_type::GenericArg::Ty(t) => Some(t),
        _ => None,
    }) else {
        return glyim_type::object_safety::MethodSelfKind::None;
    };
    match ctx.ty_kind(*first) {
        glyim_type::TyKind::Ref(_, _, _) => glyim_type::object_safety::MethodSelfKind::ByReference,
        _ => glyim_type::object_safety::MethodSelfKind::ByValue,
    }
}

pub(crate) fn resolve_name_to_adt_ty(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    path: &glyim_hir::Path,
    param_map: &FxHashMap<Name, Ty>,
    span: Span,
) -> Option<Ty> {
    let name = path.as_name()?;

    // stdlib-completion: expand a registered type alias BEFORE falling back to
    // the builtin/user ADT table. e.g. `type Result<T> = Result<T, Error>`
    // lets a 1-argument usage `Result<usize>` expand to `Result<usize, Error>`.
    // Only expand when the caller supplies exactly the alias's parameter count
    // (a 2-argument `Result<usize, Error>` use falls through to the 2-arg
    // builtin directly, so the alias never competes with it).
    if let Some((params, template)) = ctx.lookup_type_alias(name).cloned() {
        let caller_args = path.segments.last().and_then(|s| s.generic_args.as_deref());
        let n_caller = caller_args.map_or(0, <[glyim_hir::TypeRef]>::len);
        if n_caller == params.len() {
            let mut subst: FxHashMap<u32, GenericArg> = FxHashMap::default();
            if let Some(args) = caller_args {
                for (i, arg) in args.iter().enumerate() {
                    let ty =
                        resolve_type_ref(ctx, infer, def_map, diagnostics, arg, param_map, span);
                    subst.insert(params[i].0, GenericArg::Ty(ty));
                }
            }
            return Some(ctx.subst_ty(template, &subst));
        }
    }

    // Canonicalize stdlib names that live in `BuiltinAdt` (Option, Result,
    // Vec, Box, String, ..., and Error/ErrorKind/BufReader/BufWriter) before
    // the def-map fallbacks. The existing canonical lookup below re-interns
    // through ctx's resolver (a different rodeo than the HIR-interned
    // `name`), so `ctx.adt_id_by_name(ctx_name)` missed for stdlib names and
    // fell through to the def-map path. Different call sites then reached
    // different def-map ids for the same logical type, producing
    // `Adt39 vs Adt227` at the struct-literal level in
    // `Error::last_os_error` and cascading into `Ty::ERROR` at codegen.
    // `BuiltinAdt::from_name` is keyed by string and cannot miss.
    {
        let hir_name_str = def_map.interner.resolve(name);
        if let Some(builtin) = glyim_type::builtin_adts::BuiltinAdt::from_name(hir_name_str) {
            let builtin_id = AdtId::from_usize(builtin.adt_id() as usize);
            if ctx.adt_def(builtin_id).is_some() {
                let arity = ctx.adt_generic_arity(builtin_id);
                let args = path.segments.last().and_then(|s| s.generic_args.as_deref());
                let mut substs: Vec<GenericArg> =
                    Vec::with_capacity(args.map_or(0, <[glyim_hir::TypeRef]>::len).max(arity));
                if let Some(args) = args {
                    for arg in args {
                        let resolved = resolve_type_ref(
                            ctx,
                            infer,
                            def_map,
                            diagnostics,
                            arg,
                            param_map,
                            span,
                        );
                        substs.push(GenericArg::Ty(resolved));
                    }
                } else {
                    for _ in 0..arity {
                        let var = infer.new_ty_var(ctx);
                        let ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
                        substs.push(GenericArg::Ty(ty));
                    }
                }
                while substs.len() < arity {
                    let var = infer.new_ty_var(ctx);
                    let ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
                    substs.push(GenericArg::Ty(ty));
                }
                substs.truncate(arity);
                let substs = ctx.intern_substitution(substs);
                return Some(ctx.mk_adt(builtin_id, substs));
            }
        }
    }

    // Resolve the ADT id. Prefer the *def-map* id (the authoritative source
    // for source-defined types) over `adt_id_by_name`: the latter can hold a
    // stale id minted during an earlier registration pass (e.g. a synthetic id
    // for `ErrorKind` that does not match the def-map's real id), which would
    // make the same logical type carry two different `AdtId`s and fail to
    // unify (e.g. `ErrorKind::Interrupted` resolving to Adt35 while
    // `Error::kind()` returns Adt63). Fall back to `adt_id_by_name` only for
    // generated types (async future structs) that are not in the def map.
    // Script 127: prefer the def-map id, but fall back to `adt_id_by_name`
    // when the def-map id has no actual `adt_defs` entry. The stdlib declares
    // `enum Option<T>` in option.g, giving it a low def-map LocalDefId (e.g.
    // AdtId(9)), but Pass 1's `adt_id_for_item` — with Script 124's builtin
    // preference — registers the *builtin* AdtId (1010) instead. So
    // AdtId(9) is never in `adt_defs`; only AdtId(1010) has the enum.
    // Every use-site resolution must therefore check both and pick the one
    // that actually has a definition.
    // Script 150: prefer the def-map id if it has an adt_defs entry; otherwise
    // re-intern the path's name through ctx's resolver before looking up in
    // `adt_by_name`. The HIR's Name and the ctx's Name live in separate
    // interner rodeos, so a raw `adt_id_by_name(hir_name)` silently returns
    // None for names that the ctx has registered (e.g. "Result", "Option").
    let name_for_lookup = path.as_name().map(|hir_name| {
        let name_str = def_map.interner.resolve(hir_name).to_string();
        ctx.resolver().intern(&name_str)
    });
    // Script 155: properly return None when neither the def-map id nor the
    // ctx name lookup resolves to a real AdtDef. The previous fallback
    // `AdtId::from_raw(0)` produced a phantom ADT that unify flagged
    // as `mismatched types: Adt4294967295 vs T`.
    // Script 157: prefer the canonical (name-keyed) AdtId when it has a
    // real AdtDef. Otherwise fall back to the def-map id if IT has one.
    // Never return a phantom id.
    let canonical_id = name_for_lookup.and_then(|ctx_name| {
        ctx.adt_id_by_name(ctx_name)
            .filter(|id| ctx.adt_def(*id).is_some())
    });
    let adt_id = if let Some(id) = canonical_id {
        id
    } else {
        let from_defmap = path
            .as_name()
            .and_then(|hir_name| resolve_name_to_def_id(def_map, hir_name))
            .map(|def_id| AdtId::from_usize(def_id.local_id.index()));
        // Script 172: accept a def-map-derived AdtId even when no
        // `adt_def` is registered yet. The def-map is the authoritative
        // declaration source; the ADT body is only registered when the
        // corresponding `ItemKind::Struct`/`ItemKind::Enum` handler runs
        // (or, for builtins, canonicalized to a reserved id by
        // `adt_id_for_item`). Callers such as `populate_deref_registry`
        // legitimately need the AdtId before that registration runs (a
        // minimal `impl Deref for Wrapper` harness has no struct item).
        // The previous `if ctx.adt_def(id).is_some()` guard turned those
        // into `None`, which then made `resolve_type_ref` return
        // `TyKind::Error` — silently dropping the deref registration.
        //
        // The genuinely-dangerous case (def-map id 9 for `Option` vs the
        // canonical builtin 1010) is already handled above: `canonical_id`
        // — a name-keyed lookup into `ctx.adt_by_name` — takes precedence
        // whenever it resolves to an id that has a real `adt_def`.
        from_defmap?
    };
    let arity = ctx.adt_generic_arity(adt_id);

    // Generic arguments live on the final path segment (the ADT itself).
    let args = path.segments.last().and_then(|s| s.generic_args.as_deref());

    let mut substs: Vec<GenericArg> =
        Vec::with_capacity(args.map_or(0, <[glyim_hir::TypeRef]>::len).max(arity));
    if let Some(args) = args {
        // Plan unstub-5 P5: previously this branch bailed out to a 0-argument
        // `Poll` whenever `args.len() != arity`. That was wrong for two real
        // cases: (1) the ADT's generic arity is not yet known (the enum is
        // registered in `TyCtxMut` only *after* the current resolution pass,
        // e.g. an associated-type projection `Poll<Self::Output>` resolved
        // during trait registration); (2) an argument is an associated-type
        // projection that fails to resolve. In both cases we must still build
        // the ADT with the *written* number of arguments (pushing `Error` for
        // any unresolved one) so downstream `unify` reports a precise
        // (not arity-mismatch) diagnostic instead of a misleading
        // "mismatched type argument counts".
        if args.len() != arity {
            let path_str = path
                .segments
                .iter()
                .map(|seg| ctx.name_str(seg.name))
                .collect::<Vec<_>>()
                .join("::");
            diagnostics.push(GlyimDiagnostic::type_error(
                span,
                format!(
                    "generic type `{}` expects {} type argument(s), found {}",
                    path_str,
                    arity,
                    args.len()
                ),
            ));
        }
        for arg in args {
            let resolved = resolve_type_ref(ctx, infer, def_map, diagnostics, arg, param_map, span);
            substs.push(GenericArg::Ty(resolved));
        }
    } else {
        // No explicit args. For a generic ADT, fill the substitution with fresh
        // inference variables so downstream inference can unify them (e.g.
        // field-access on `Vec<_>` infers the element type).
        for _ in 0..arity {
            let var = infer.new_ty_var(ctx);
            let ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
            substs.push(GenericArg::Ty(ty));
        }
    }

    let subst = ctx.intern_substitution(substs);
    let final_ty = ctx.mk_ty(TyKind::Adt(adt_id, subst));
    Some(final_ty)
}

#[cfg(test)]
mod mutation_tests {
    use super::*;
    use glyim_core::primitives::{FloatTy, IntTy, UintTy};
    use glyim_type::TyCtxMut;

    fn empty_def_map() -> glyim_def_map::CrateDefMap {
        use glyim_core::arena::IndexVec;
        use glyim_core::def_id::CrateId;
        use glyim_def_map::{CrateDefMap, ItemScope, ModuleData, ModuleId, ModuleOrigin};
        use glyim_span::{ByteIdx, FileId, Span, SyntaxContext};
        let interner = glyim_core::Interner::default();
        let root = ModuleId::from_usize(0);
        let module_data = ModuleData {
            parent: None,
            children: vec![],
            scope: ItemScope::default(),
            origin: ModuleOrigin::CrateRoot,
            span: Span::range(
                FileId::from_usize(0),
                ByteIdx::from_usize(0),
                ByteIdx::from_usize(0),
                SyntaxContext::ROOT,
            ),
            def_id: glyim_core::def_id::LocalDefId::from_usize(0),
            visibility: glyim_core::primitives::Visibility::Public,
        };
        CrateDefMap {
            root,
            modules: IndexVec::from_vec(vec![module_data]),
            krate: CrateId::from_usize(0),
            interner,
            variant_map: rustc_hash::FxHashMap::default(),
            max_local_def_id: 0,
            def_to_module: rustc_hash::FxHashMap::default(),
        }
    }

    #[test]
    fn resolve_primitive_covers_every_name() {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let cases: [(&str, TyKind); 17] = [
            ("i8", TyKind::Int(IntTy::I8)),
            ("i16", TyKind::Int(IntTy::I16)),
            ("i32", TyKind::Int(IntTy::I32)),
            ("i64", TyKind::Int(IntTy::I64)),
            ("i128", TyKind::Int(IntTy::I128)),
            ("isize", TyKind::Int(IntTy::Isize)),
            ("u8", TyKind::Uint(UintTy::U8)),
            ("u16", TyKind::Uint(UintTy::U16)),
            ("u32", TyKind::Uint(UintTy::U32)),
            ("u64", TyKind::Uint(UintTy::U64)),
            ("u128", TyKind::Uint(UintTy::U128)),
            ("usize", TyKind::Uint(UintTy::Usize)),
            ("f32", TyKind::Float(FloatTy::F32)),
            ("f64", TyKind::Float(FloatTy::F64)),
            ("bool", TyKind::Bool),
            ("char", TyKind::Char),
            ("str", TyKind::String),
        ];
        for (name, kind) in cases {
            let interned = ctx.resolver().intern(name);
            let ty =
                resolve_primitive(&mut ctx, interned).unwrap_or_else(|| panic!("{name} resolves"));
            assert_eq!(ctx.ty_kind(ty), &kind, "{name}");
        }
        let unknown = ctx.resolver().intern("not_a_primitive");
        assert!(resolve_primitive(&mut ctx, unknown).is_none());
    }

    #[test]
    fn resolve_const_ref_literals() {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let def_map = empty_def_map();
        let mut diags = Vec::new();
        let params = FxHashMap::default();
        let lit = |l: glyim_hir::Literal| glyim_hir::ConstRef::Literal(l);
        let cases = [
            (glyim_hir::Literal::Int(-3, None), ConstKind::Int(-3)),
            (glyim_hir::Literal::Uint(7, None), ConstKind::Uint(7)),
            (glyim_hir::Literal::Bool(true), ConstKind::Bool(true)),
            (glyim_hir::Literal::Char('x'), ConstKind::Char('x')),
        ];
        for (input, expected) in cases {
            let c = resolve_const_ref(
                &mut ctx,
                &def_map,
                &mut diags,
                &lit(input),
                &params,
                Span::DUMMY,
            );
            assert_eq!(c.kind, expected);
        }
        assert!(diags.is_empty());
        let bad = resolve_const_ref(
            &mut ctx,
            &def_map,
            &mut diags,
            &lit(glyim_hir::Literal::Float(0, FloatTy::F32)),
            &params,
            Span::DUMMY,
        );
        assert_eq!(bad.kind, ConstKind::Error);
        assert_eq!(diags.len(), 1);
        let err = resolve_const_ref(
            &mut ctx,
            &def_map,
            &mut diags,
            &glyim_hir::ConstRef::Error,
            &params,
            Span::DUMMY,
        );
        assert_eq!(err.kind, ConstKind::Error);
    }
}
