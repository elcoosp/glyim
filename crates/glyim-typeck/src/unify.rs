//! Unification and type resolution logic for `FnCtxt`.

use glyim_core::def_id::{AdtId, ConstDefId, FnDefId, StaticDefId};
use glyim_core::interner::Name;
use glyim_diag::{ErrorGuaranteed, GlyimDiagnostic, emit_diag, emit_error_diag};
use glyim_hir::*;
use glyim_solve::InferenceTable;
use glyim_span::Span;
use glyim_type::{FieldIdx, FnSig, GenericArg, InferVar, Ty, TyCtxMut, TyKind};

use crate::check_body::FnCtxt;
use crate::thir;

/// Collect the indices of every `TyKind::Param` reachable from `ty`.
fn collect_ty_param_indices(ctx: &TyCtxMut, ty: Ty, out: &mut rustc_hash::FxHashSet<u32>) {
    let mut stack: Vec<Ty> = vec![ty];
    while let Some(t) = stack.pop() {
        match ctx.ty_kind(t) {
            TyKind::Param(p) => {
                out.insert(p.index);
            }
            TyKind::Adt(_, s)
            | TyKind::FnDef(_, s)
            | TyKind::Closure(_, s)
            | TyKind::Tuple(s)
            | TyKind::Opaque(_, s) => {
                for a in ctx.substitution_args(*s) {
                    if let GenericArg::Ty(tt) = a {
                        stack.push(*tt);
                    }
                }
            }
            TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) => stack.push(*inner),
            TyKind::Slice(e) | TyKind::Array(e, _) => stack.push(*e),
            TyKind::FnPtr(fsig) => {
                stack.push(fsig.output);
                for a in ctx.substitution_args(fsig.inputs) {
                    if let GenericArg::Ty(tt) = a {
                        stack.push(*tt);
                    }
                }
            }
            _ => {}
        }
    }
}

impl FnCtxt<'_> {
    pub fn expr_span(&self, expr_id: ExprId) -> Span {
        if (expr_id.to_raw() as usize) < self.body.expr_spans.len() {
            self.body.expr_spans[expr_id]
        } else {
            Span::DUMMY
        }
    }

    pub fn fresh_infer_ty(&mut self) -> Ty {
        let var = self.infer.new_ty_var(self.ctx);
        self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
    }

    pub fn unify(&mut self, a: Ty, b: Ty, span: Span) -> bool {
        self.unify_carry(a, b, span).unwrap_or(false)
    }

    /// `unify_carry`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: the token-returning face of
    /// [`FnCtxt::unify`]. Callers that fabricate an error type from a
    /// failed unification must take the `Err` token and build the
    /// error type through it (`FnCtxt::error_ty_from`); the plain
    /// [`FnCtxt::unify`] face is for fire-and-forget sites whose
    /// diagnostics already carry the failure.
    pub fn unify_carry(&mut self, a: Ty, b: Ty, span: Span) -> Result<bool, ErrorGuaranteed> {
        // CT-2 M3.4: neither a diagnosed error type nor an unknown fill
        // is unifiable material — bail without inventing new facts.
        if self.ctx.is_unresolved(a) || self.ctx.is_unresolved(b) {
            return Ok(false);
        }
        match self.infer.unify(self.ctx, a, b, span) {
            Ok(_) => Ok(true),
            Err(diags) => {
                let mut token = None;
                for diag in diags {
                    if let Some(guar) = emit_diag(self.diagnostics, diag) {
                        token = Some(guar);
                    }
                }
                token.map_or(Ok(false), Err)
            }
        }
    }

    /// `error_ty`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: emit a type error and return the
    /// token-carrying error type in one step. This replaces the
    /// push-diagnostic-then-return-`Ty::ERROR` pair: the returned type
    /// is type-level proof that the diagnostic was emitted.
    pub fn error_ty(&mut self, span: Span, msg: impl Into<String>) -> Ty {
        let diag = GlyimDiagnostic::type_error(span, msg);
        let token = emit_error_diag(self.diagnostics, diag);
        self.error_ty_from(token)
    }

    /// `error_ty_from`.
    ///
    /// Wrap an already-held [`ErrorGuaranteed`] (minted by this
    /// context, a failed [`FnCtxt::unify_carry`], or extracted from a
    /// propagated child error via `TyCtx::error_guar`) into the
    /// token-carrying error type. Tokenless fabrication is
    /// unrepresentable.
    pub fn error_ty_from(&mut self, guar: ErrorGuaranteed) -> Ty {
        self.ctx.alloc_error_ty(guar)
    }

    /// `carry_child_error`.
    ///
    /// Propagation face: if `ty` is a token-carrying error type,
    /// re-intern it (the token rides along); `None` otherwise. Used by
    /// parent expressions whose former
    /// `if child == Ty::ERROR { Ty::ERROR }` shape now carries the
    /// *original* failure proof instead of fabricating a fresh one.
    pub fn carry_child_error(&mut self, ty: Ty) -> Option<Ty> {
        self.ctx
            .error_guar(ty)
            .map(|guar| self.ctx.alloc_error_ty(guar))
    }

    pub fn lookup_field_ty(&mut self, adt_id: AdtId, field: Name, span: Span) -> Ty {
        if let Some(field_idx) = self.ctx.field_index(adt_id, field)
            && let Some(def) = self.ctx.adt_def(adt_id)
            && let Some(field_def) = def.fields.get(FieldIdx::from_usize(field_idx))
        {
            let field_ty = field_def.ty;
            return field_ty;
        }
        // CT-2 M3.4: emit + carry the minted token.
        let token = emit_error_diag(
            self.diagnostics,
            GlyimDiagnostic::type_error(
                span,
                format!("no field `{}` in ADT", self.ctx.name_str(field)),
            ),
        );
        self.error_ty_from(token)
    }

    pub fn check_path(&mut self, path: &Path, span: Span) -> (thir::Expr, Ty) {
        // Every path the parser produces has at least one segment, but a
        // defensively-empty path must be a diagnostic, not an index panic.
        // Bind the last segment once; all uses below go through `last_seg`.
        let Some(last_seg) = path.segments.last() else {
            // CT-2 M3.4: emit + carry the minted token.
            let token = emit_error_diag(
                self.diagnostics,
                GlyimDiagnostic::type_error(span, "empty path in value position".to_string()),
            );
            return (thir::Expr::err(span), self.error_ty_from(token));
        };
        // 1. Local variable (already bound in this scope).
        if let Some(name) = path.as_name() {
            if let Some(var_info) = self.env.lookup_by_name(name) {
                self.capture_log.push((var_info.id, var_info.ty, false));
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::VarRef(var_info.id),
                    ty: var_info.ty,
                    span,
                };
                return (thir_expr, var_info.ty);
            }
            // 1b. Bare enum-variant value path (`Ok`, `Err`, `Some`, `None`).
            //     The Rust prelude references these by bare name, so search
            //     every registered enum's variant list (builtins live in
            //     `TyCtxMut`, not the def-map value namespace).
            //
            //     IMPORTANT (glyim-v2 stdlib handoff, Issue 1/3): restricted to
            //     the small set of names the prelude makes bare-accessible and
            //     that user code cannot unambiguously redeclare. This search is
            //     unscoped — it matches ANY registered ADT, builtin or
            //     user-declared, by variant name alone — so a name like
            //     `Ready`/`Pending` (`Poll`, which is NOT a prelude item and is
            //     routinely redeclared by user code) must NOT be matched here;
            //     doing so risks resolving to the wrong `Poll` depending on
            //     hashmap iteration order (this is what caused the
            //     `nested_async_single_await_compiles` regression via the
            //     mirror-image bug in `check_pat.rs`). Qualified `Poll::Ready`
            //     still resolves correctly below via scoped path resolution
            //     (step 0), which is unambiguous.
            let bare_name = self.ctx.name_str(name);
            // `drop(x)` — the stdlib calls the builtin drop function
            // directly (`sync.g`'s `Condvar::wait` does `drop(mutex_guard)`).
            // It has no source definition, so resolve it here to a synthetic
            // unit-returning fn value rather than an unresolved-name error.
            if bare_name == "drop" {
                let substs = self.ctx.intern_substitution(vec![]);
                let fn_id = FnDefId::from_usize((u32::MAX - 4) as usize);
                let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, substs));
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::FnRef(fn_id),
                    ty: fn_ty,
                    span,
                };
                return (thir_expr, fn_ty);
            }
            let bare_safe = matches!(
                bare_name,
                "None" | "Some" | "Ok" | "Err" | "Less" | "Equal" | "Greater"
            );
            if bare_safe {
                if let Some((adt_id, variant_idx)) = self.ctx.variant_by_name(name) {
                    // Bare-name variant: no enum segment to carry a turbofish.
                    return self.variant_expr(adt_id, variant_idx, span, None);
                }
            }
        }

        // 1c. LANG-SYN-NESTED-FN: a single-segment name of a `fn` item
        // nested in the enclosing body (or a sibling/self when checking a
        // nested fn's own body). Locals were consulted in step 1, so a
        // local binding shadows a nested fn of the same name. Nested fns
        // have no def-map entry, so resolve through the per-body
        // `nested_fns` map populated by `check_body` and return an
        // `FnRef` exactly like the def-map function branch in step 2.
        if let Some(name) = path.as_name()
            && let Some(&fn_def_id) = self
                .nested_fns
                .iter()
                .filter(|((lo, hi), n, _)| {
                    *n == name && *lo <= span.lo().to_usize() && span.hi().to_usize() <= *hi
                })
                // Innermost containing block wins.
                .min_by_key(|((lo, hi), _, _)| hi - lo)
                .map(|(_, _, id)| id)
        {
            let explicit_args: Option<&[glyim_hir::TypeRef]> =
                path.segments.last().and_then(|s| s.generic_args.as_deref());
            let substs = if let Some(args) = explicit_args {
                let mut resolved: Vec<GenericArg> = Vec::with_capacity(args.len());
                for ty_ref in args {
                    let ty = crate::tyconv::resolve_type_ref(
                        self.ctx,
                        self.infer,
                        self.def_map,
                        self.diagnostics,
                        ty_ref,
                        &self.param_map,
                        span,
                    );
                    resolved.push(GenericArg::Ty(ty));
                }
                self.ctx.intern_substitution(resolved)
            } else {
                self.ctx.intern_substitution(vec![])
            };
            let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, substs));
            let thir_expr = thir::Expr {
                kind: thir::ExprKind::FnRef(fn_def_id),
                ty: fn_ty,
                span,
            };
            return (thir_expr, fn_ty);
        }

        // 2. Value-namespace resolution through the def map (functions, consts,
        //    enum variants). Single- and multi-segment paths both flow through
        //    `Resolver::resolve_path`, which walks the module tree and returns a
        //    `PerNs` with separate type/value namespaces (plan: value paths).
        let core_path = glyim_core::Path {
            segments: path
                .segments
                .iter()
                .map(|s| glyim_core::PathSegment {
                    name: s.name,
                    generic_args: None,
                })
                .collect(),
            kind: path.kind,
        };
        let resolved = {
            let resolver = glyim_def_map::Resolver::new(
                &self.def_map.modules,
                self.def_map.root,
                self.current_module,
            );
            resolver.resolve_path(&core_path)
        };

        if let Some((local, _vis)) = resolved.values {
            // Enum variant value path. `Color::Red` (unit) is a value of the
            // enum type; `Some` / `Color::Green` (data-carrying) is a
            // constructor callable as `Some(x)`. The def map registers each
            // variant in the value namespace with a reverse map
            // variant_local -> (enum_local, VariantIdx).
            if let Some((enum_local, variant_idx)) = self.def_map.variant_map.get(&local) {
                // Script 139: canonicalize the enum's AdtId. `enum_local`
                // is the def-map id (e.g. Adt9 for the stdlib's Option), but
                // the actual `AdtDef` is registered under the canonical
                // builtin id (1010). Without this, every `Option::Some(x)`
                // produced Adt9 which never unified with Adt1010.
                let adt_id = crate::canonical_enum_adt_id(self.ctx, self.def_map, *enum_local);
                // Plan unstub-5 P5: for a *generic* enum `Poll<T>`, the variant
                // value/pattern type must carry one inference variable per
                // generic parameter (so `Poll::Ready(x)` infers `Poll<i32>`
                // against an expected `Poll<i32>`), NOT a 0-argument `Poll`.
                // Building `Poll<>` here produced a spurious "mismatched type
                // argument counts" when the expected type was `Poll<i32>`.
                let arity = self.ctx.adt_generic_arity(adt_id);
                // Fresh inference var per generic parameter, plus a
                // `param_index -> var` map so the variant's *declared* field
                // types (`Param(T)`) can be substituted through the vars
                // before becoming the constructor's input types. Without the
                // substitution the ctor's formal input stayed the rigid
                // `Param(T)`; a concrete argument (`7u64`) then never linked
                // `T := u64`, so `MyOpt::S(7u64)` left the enum's generic
                // argument unsolved (`Adt1<<error>>` in MIR) and codegen's
                // `layout_of` failed with `UnknownType(Ty::ERROR)`.
                // Explicit turbofish on the enum segment
                // (`MyOpt::<u64>::S(x)`): resolve those type args and seed
                // the substitution with them. Without this the fresh
                // inference var stood in for `T` and, when the argument
                // could not pin it (e.g. an integer literal `7` defaulting
                // to `i32`), the enum's generic argument silently defaulted.
                // The turbofish is written on the *enum* path segment
                // (`segments[0]` for `Enum::<..>::Variant`), so read it from
                // the first segment that carries `generic_args`.
                let explicit_args: Option<Vec<glyim_hir::TypeRef>> =
                    path.segments.iter().find_map(|s| s.generic_args.clone());
                let mut subst_map: rustc_hash::FxHashMap<u32, GenericArg> =
                    rustc_hash::FxHashMap::default();
                let mut subst_args: Vec<GenericArg> = Vec::with_capacity(arity);
                for i in 0..arity {
                    let seeded =
                        explicit_args
                            .as_ref()
                            .and_then(|args| args.get(i))
                            .map(|ty_ref| {
                                crate::tyconv::resolve_type_ref(
                                    self.ctx,
                                    self.infer,
                                    self.def_map,
                                    self.diagnostics,
                                    ty_ref,
                                    &self.param_map,
                                    span,
                                )
                            });
                    let arg_ty = match seeded {
                        // CT-2 M3.4: unresolved seed -> fresh infer var.
                        Some(t) if !self.ctx.is_unresolved(t) => t,
                        _ => {
                            let var = self.infer.new_ty_var(self.ctx);
                            self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
                        }
                    };
                    subst_map.insert(i as u32, GenericArg::Ty(arg_ty));
                    subst_args.push(GenericArg::Ty(arg_ty));
                }
                let substs = self.ctx.intern_substitution(subst_args);
                let enum_ty = self.ctx.mk_ty(TyKind::Adt(adt_id, substs));

                // Data-carrying variant (has fields) => a constructor value
                // of function type `fn(field_tys) -> Enum`. Reuse the existing
                // `FnDefId` call machinery by registering a fn-sig for the
                // variant's value `LocalDefId`.
                let has_fields = self
                    .ctx
                    .adt_def(adt_id)
                    .and_then(|def| def.variants.get(variant_idx.index()))
                    .is_some_and(|v| !v.fields.is_empty());

                if has_fields {
                    let ctor_fn_def_id = self.ctx.alloc_variant_ctor_fn_def_id();
                    let declared_field_tys: Vec<Ty> = self
                        .ctx
                        .adt_def(adt_id)
                        .and_then(|def| def.variants.get(variant_idx.index()))
                        .map(|v| v.fields.iter().map(|f| f.ty).collect())
                        .unwrap_or_default();
                    let field_tys: Vec<Ty> = declared_field_tys
                        .iter()
                        .map(|t| self.ctx.subst_ty(*t, &subst_map))
                        .collect();
                    let inputs = self.ctx.intern_substitution(
                        field_tys.iter().map(|t| GenericArg::Ty(*t)).collect(),
                    );
                    self.ctx.register_fn_sig(
                        ctor_fn_def_id,
                        FnSig {
                            inputs,
                            output: enum_ty,
                            c_variadic: false,
                            unsafety: glyim_core::primitives::Safety::Safe,
                            abi: glyim_core::primitives::Abi::Glyim,
                        },
                    );
                    let fn_ty = self.ctx.mk_ty(TyKind::FnDef(ctor_fn_def_id, substs));
                    let thir_expr = thir::Expr {
                        kind: thir::ExprKind::VariantCtor {
                            adt_id,
                            variant_idx: *variant_idx,
                        },
                        ty: fn_ty,
                        span,
                    };
                    return (thir_expr, fn_ty);
                }

                // Unit variant => a value of the enum type.
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::VariantRef(adt_id, *variant_idx),
                    ty: enum_ty,
                    span,
                };
                return (thir_expr, enum_ty);
            }

            // User enum variant referenced as a 2-segment path (e.g.
            // `FileType::Regular`) whose variant local is not in `variant_map`
            // (only some enums register there). Resolve the first segment to an
            // ADT and match the variant by name, then build the value via the
            // shared `variant_expr` helper (handles unit vs data-carrying).
            if path.segments.len() == 2 {
                let enum_path = glyim_hir::Path {
                    segments: vec![glyim_hir::PathSegment {
                        name: path.segments[0].name,
                        generic_args: None,
                    }],
                    kind: glyim_core::path::PathKind::Plain,
                };
                if let Some(adt_ty) = crate::tyconv::resolve_name_to_adt_ty(
                    self.ctx,
                    self.infer,
                    self.def_map,
                    &mut Vec::new(),
                    &enum_path,
                    &rustc_hash::FxHashMap::default(),
                    span,
                ) {
                    if let glyim_type::TyKind::Adt(adt_id, _) = self.ctx.ty_kind(adt_ty) {
                        if let Some(variant_idx) = self
                            .ctx
                            .adt_def(*adt_id)
                            .and_then(|def| {
                                def.variants
                                    .iter()
                                    .position(|v| v.name == path.segments[1].name)
                            })
                            .map(|i| glyim_core::def_id::VariantIdx::from_usize(i))
                        {
                            // §3.5.24 Bug B: forward the enum segment's
                            // turbofish so `Option::<i32>::None` carries
                            // `i32` into the substitution.
                            return self.variant_expr(
                                *adt_id,
                                variant_idx,
                                span,
                                path.segments[0].generic_args.as_deref(),
                            );
                        }
                    }
                }
            }

            let fn_def_id = FnDefId::from_usize(local.index());
            if self.ctx.fn_sig(fn_def_id).is_some() {
                // Turbofish: `path.segments.last().generic_args` carries the
                // explicit type arguments written after `::<...>`
                // (`id::<i32>(x)`). Resolve them and build the callee's
                // `FnDef` substitution from the concrete types, so an
                // explicitly-instantiated generic fn carries the correct
                // substs even when no argument infers the parameter
                // (`fn unused<T>(x: i32)` called as `unused::<i32>(1)`).
                //
                // Previously the substs were unconditionally empty here and
                // the `Call` arm re-derived them from argument types only, so
                // a turbofish that the arguments did not confirm was dropped:
                // `unused::<i32>(1)` monomorphized as `unused` with zero
                // generic args, and the generic-body `T` was lost.
                let explicit_args: Option<&[glyim_hir::TypeRef]> =
                    path.segments.last().and_then(|s| s.generic_args.as_deref());
                let substs = if let Some(args) = explicit_args {
                    let mut resolved: Vec<GenericArg> = Vec::with_capacity(args.len());
                    for ty_ref in args {
                        let ty = crate::tyconv::resolve_type_ref(
                            self.ctx,
                            self.infer,
                            self.def_map,
                            self.diagnostics,
                            ty_ref,
                            &self.param_map,
                            span,
                        );
                        resolved.push(GenericArg::Ty(ty));
                    }
                    self.ctx.intern_substitution(resolved)
                } else {
                    self.ctx.intern_substitution(vec![])
                };
                let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, substs));
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::FnRef(fn_def_id),
                    ty: fn_ty,
                    span,
                };
                return (thir_expr, fn_ty);
            }
            // A static item in the value namespace: emit a `StaticRef`
            // carrying the static's value type. Checked *before* `const_ty`
            // because typeck aliases statics into `const_tys` (so
            // `PipelineLowerCtx::const_value` can recover the type for the
            // initializer); without this ordering, a `static` would resolve
            // to `ConstRef` (folded to its initial value) and `static mut`
            // writes would land in a discarded stack temp.
            let static_def_id = StaticDefId::from_usize(local.index());
            if let Some(static_ty) = self.ctx.static_ty(static_def_id) {
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::StaticRef(static_def_id),
                    ty: static_ty,
                    span,
                };
                return (thir_expr, static_ty);
            }
            // A constant in the value namespace: emit a `ConstRef` carrying the
            // constant's value type. The def map is the source of truth for the
            // LocalDefId; convert it to a ConstDefId for the THIR node.
            let const_def_id = ConstDefId::from_usize(local.index());
            if let Some(const_ty) = self.ctx.const_ty(const_def_id) {
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::ConstRef(const_def_id),
                    ty: const_ty,
                    span,
                };
                return (thir_expr, const_ty);
            }
            // Resolved to a value that is neither a registered function nor a
            // registered constant (e.g. an enum variant, which needs a
            // dedicated `VariantRef` THIR node). Report a clear error.
            {
                let segs: Vec<String> = path
                    .segments
                    .iter()
                    .map(|s| self.ctx.name_str(s.name).to_string())
                    .collect();
                // CT-2 M3.4: emit + carry the minted token.
                let token = emit_error_diag(
                    self.diagnostics,
                    GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "enum-variant value paths are not yet supported: `{}` (local={:?})",
                            segs.join("::"),
                            local
                        ),
                    ),
                );
                return (thir::Expr::err(span), self.error_ty_from(token));
            }
        }

        // 2c. Builtin inherent associated function `Adt::fn` (e.g. `Vec::new()`,
        //     `String::with_capacity`, `Result::unwrap`). These are *not* enum
        //     variants and *not* (always) trait methods; they are the builtin
        //     collection/scalar constructors accessed path-style. The first
        //     segment resolves to a builtin ADT (Vec/String/Result/Option); the
        //     second is looked up in the builtin-method table (which also holds
        //     associated functions registered without a receiver).
        if path.segments.len() >= 2 {
            // Script 220: accept 2+ segment paths. `alloc::Layout::from_size_align`
            // (3 segments) uses everything before the final segment as the
            // type path, and the final segment as the method name. Without
            // this, only `Layout::from_size_align` (2 segments) resolved,
            // so stdlib code like boxed.g's `Layout::from_size_align(...)`
            // called from `mod alloc`'s peer modules (which must write
            // `alloc::Layout::from_size_align`) produced
            // "unresolved value path" and cascading `.expect()` errors.
            let adt_path = glyim_hir::Path {
                segments: path.segments[..path.segments.len() - 1]
                    .iter()
                    .map(|s| glyim_hir::PathSegment {
                        name: s.name,
                        generic_args: s.generic_args.clone(),
                    })
                    .collect(),
                kind: glyim_core::path::PathKind::Plain,
            };
            // Try strict ADT resolution first; fall back to the broader
            // `resolve_path_type` only when it fails. The fallback lets a
            // primitive first segment like `str::from_utf8` resolve to
            // `TyKind::String` (the closure below then maps it to the
            // synthetic `str` table id 1061). Doing the fallback *only on
            // `None`* keeps all previously-working cases — e.g. `extern "C"`
            // blocks and bare path resolution — on the strict path.
            let adt_ty_resolved = match crate::tyconv::resolve_name_to_adt_ty(
                self.ctx,
                self.infer,
                self.def_map,
                &mut Vec::new(),
                &adt_path,
                &rustc_hash::FxHashMap::default(),
                span,
            ) {
                Some(t) => t,
                None => crate::tyconv::resolve_path_type(
                    self.ctx,
                    self.infer,
                    self.def_map,
                    &mut Vec::new(),
                    &adt_path,
                    &rustc_hash::FxHashMap::default(),
                    span,
                ),
            };
            // Script 326: primitive associated constants (`usize::MAX`,
            // `u32::MAX`, `u8::MIN`, …). The 2c branch resolves the type
            // path via `resolve_name_to_adt_ty` (which does not handle
            // primitives) and would fall through. Handle the primitive
            // `MAX`/`MIN` (and float `INFINITY`/`NAN`) set directly with
            // their real values, so `i32::MAX` is a genuine `i32` literal
            // rather than a placeholder `0` of the right type.
            {
                let first_name = self.ctx.name_str(path.segments[0].name).to_string();
                let last_name = self.ctx.name_str(last_seg.name).to_string();
                if let Some((ty, lit)) = primitive_assoc_const(self.ctx, &first_name, &last_name) {
                    let thir_expr = thir::Expr {
                        kind: thir::ExprKind::Literal(lit),
                        ty,
                        span,
                    };
                    return (thir_expr, ty);
                }
            }

            // Script 266: `Self::method` inside an impl body. The first
            // segment is the literal `Self` keyword; resolve it from the
            // body's `param_map` (seeded by `check_body`) instead of treating
            // it as a user-visible ADT name.
            //
            // Script 328: for a builtin ADT (`Vec`, `Box`, `Result`), the
            // method may live in the builtin method table; for a *user*
            // struct (`RawVec`, `String`, ...) the method is a real HIR
            // `impl` item. Try the builtin table first, and when it misses,
            // set `self_adt_hint` so the general impl scan below resolves the
            // method against the correct ADT instead of re-trying to resolve
            // the literal `Self` name via `resolve_name_to_adt_ty` (which
            // fails — `Self` is not an ADT name).
            let self_kw = self.ctx.resolver().intern("Self");
            let first_is_self = path.segments[0].name == self_kw;
            let mut self_adt_hint: Option<(glyim_core::def_id::AdtId, glyim_type::Ty)> = None;
            if first_is_self {
                if let Some(self_ty) = self.param_map.get(&self_kw).copied() {
                    if let glyim_type::TyKind::Adt(adt_id, _) = self.ctx.ty_kind(self_ty) {
                        if let Some((fn_id, sig)) =
                            self.ctx.lookup_builtin_method(*adt_id, last_seg.name)
                        {
                            let output = sig.output;
                            let empty_substs = self.ctx.intern_substitution(vec![]);
                            let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, empty_substs));
                            let thir_expr = thir::Expr {
                                kind: thir::ExprKind::FnRef(fn_id),
                                ty: fn_ty,
                                span,
                            };
                            self.ctx.register_fn_sig(
                                fn_id,
                                FnSig {
                                    inputs: sig.inputs,
                                    output,
                                    c_variadic: sig.c_variadic,
                                    unsafety: sig.unsafety,
                                    abi: sig.abi,
                                },
                            );
                            return (thir_expr, fn_ty);
                        }
                        // Builtin table miss: remember the self ADT so the
                        // impl scan below can find a user-declared method.
                        self_adt_hint = Some((*adt_id, self_ty));
                    }
                }
            }

            // Script 266: `slice::from_raw_parts` — `slice` is not an ADT
            // (it's a primitive type emitted flat), so `resolve_primitive`
            // returns None and we never map it to the synthetic slice id
            // (1060). Special-case the module-style prefix `slice` so the
            // builtin-method table can satisfy the call.
            let first_name_str = self.ctx.name_str(path.segments[0].name).to_string();
            let adt_lookup: Option<(glyim_core::def_id::AdtId, glyim_type::Ty)> =
                if let Some((adt_id, ty)) = self_adt_hint {
                    // Script 328: `Self::method` where the method is a
                    // user-declared inherent fn — bypass `adt_path` resolution
                    // (which cannot resolve the literal `Self` name) and jump
                    // straight to the HIR impl scan with the correct AdtId.
                    Some((adt_id, ty))
                } else if first_name_str == "slice" {
                    Some((glyim_core::def_id::AdtId::from_usize(1060), adt_ty_resolved))
                } else {
                    match self.ctx.ty_kind(adt_ty_resolved) {
                        glyim_type::TyKind::Adt(id, _) => Some((*id, adt_ty_resolved)),
                        // `str::from_utf8(..)` — the first segment `str` resolves
                        // to `TyKind::String` (via `resolve_primitive`), not an
                        // Adt, but the builtin table stores the primitive `str`
                        // methods under the synthetic id 1061. Route it there so
                        // path-form associated fns on `str` resolve.
                        glyim_type::TyKind::String => {
                            Some((glyim_core::def_id::AdtId::from_usize(1061), adt_ty_resolved))
                        }
                        _ => None,
                    }
                };
            if let Some((adt_id, adt_ty)) = adt_lookup {
                if let Some((fn_id, sig)) = self.ctx.lookup_builtin_method(adt_id, last_seg.name) {
                    // Instantiate the output type against the *callee* ADT's own
                    // generic substitution (so `Vec::new` yields `Vec<T>` with
                    // `T` left as a fresh inference variable, matching how the
                    // receiver-arg substitution works for method calls).
                    let mut subst: rustc_hash::FxHashMap<u32, GenericArg> =
                        rustc_hash::FxHashMap::default();
                    if let glyim_type::TyKind::Adt(_, s) = self.ctx.ty_kind(adt_ty) {
                        for (i, a) in self.ctx.substitution_args(*s).iter().enumerate() {
                            let concrete = match a {
                                GenericArg::Ty(t) => !matches!(
                                    self.ctx.ty_kind(*t),
                                    TyKind::Param(_)
                                        | TyKind::Infer(_)
                                        | TyKind::Error(_)
                                        | TyKind::Unknown
                                ),
                                _ => true,
                            };
                            if concrete {
                                subst.insert(i as u32, a.clone());
                            }
                        }
                    }
                    // Parameters that appear in the call's *inputs* are filled
                    // in by the call checker from the argument types (see the
                    // bare-`Param` formal arm in `check_expr.rs`'s call
                    // handling), so they must stay as `Param`s here. Freshening
                    // them into output-only inference vars disconnected the
                    // return type from the arguments: `let b = Box::new(21)`
                    // (no annotation) inferred `Box<Unknown>` because `Box::new`'s
                    // output was `Box<{fresh}>` and the arg-derived substitution
                    // `T := i32` could no longer reach it.
                    let mut input_params: rustc_hash::FxHashSet<u32> =
                        rustc_hash::FxHashSet::default();
                    for a in self.ctx.substitution_args(sig.inputs) {
                        if let GenericArg::Ty(t) = a {
                            collect_ty_param_indices(self.ctx, *t, &mut input_params);
                        }
                    }
                    let n_params = self
                        .ctx
                        .adt_def(match self.ctx.ty_kind(adt_ty) {
                            glyim_type::TyKind::Adt(id, _) => *id,
                            _ => adt_id,
                        })
                        .map_or(0, |d| d.generic_params.len());
                    for i in 0..(n_params as u32) {
                        if input_params.contains(&i) {
                            continue;
                        }
                        if let std::collections::hash_map::Entry::Vacant(e) = subst.entry(i) {
                            let v = self.infer.new_ty_var(self.ctx);
                            let fresh = self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)));
                            e.insert(GenericArg::Ty(fresh));
                        }
                    }
                    // Output-only parameters (e.g. `Result`'s `E` in
                    // `str::from_utf8 -> Result<&str, E>`) are not supplied by
                    // the ADT substitution above, so they would stay rigid
                    // `Param`s and reach codegen unresolved. Freshen each one
                    // to an inference variable the caller can constrain,
                    // mirroring the method-call path in `check_expr.rs`.
                    {
                        let mut missing: Vec<u32> = Vec::new();
                        let mut seen: rustc_hash::FxHashSet<u32> = rustc_hash::FxHashSet::default();
                        let mut stack: Vec<Ty> = vec![sig.output];
                        while let Some(t) = stack.pop() {
                            match self.ctx.ty_kind(t) {
                                TyKind::Param(p) => {
                                    if !subst.contains_key(&p.index)
                                        && !input_params.contains(&p.index)
                                        && seen.insert(p.index)
                                    {
                                        missing.push(p.index);
                                    }
                                }
                                TyKind::Adt(_, s)
                                | TyKind::FnDef(_, s)
                                | TyKind::Closure(_, s)
                                | TyKind::Tuple(s)
                                | TyKind::Opaque(_, s) => {
                                    for a in self.ctx.substitution_args(*s) {
                                        if let GenericArg::Ty(tt) = a {
                                            stack.push(*tt);
                                        }
                                    }
                                }
                                TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) => {
                                    stack.push(*inner);
                                }
                                TyKind::Slice(e) | TyKind::Array(e, _) => stack.push(*e),
                                TyKind::FnPtr(fsig) => {
                                    stack.push(fsig.output);
                                    for a in self.ctx.substitution_args(fsig.inputs) {
                                        if let GenericArg::Ty(tt) = a {
                                            stack.push(*tt);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        for idx in missing {
                            let v = self.infer.new_ty_var(self.ctx);
                            let fresh = self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)));
                            subst.insert(idx, GenericArg::Ty(fresh));
                        }
                    }
                    let output = self.ctx.subst_ty(sig.output, &subst);
                    let substs = self.ctx.intern_substitution(vec![]);
                    let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, substs));
                    let thir_expr = thir::Expr {
                        kind: thir::ExprKind::FnRef(fn_id),
                        ty: fn_ty,
                        span,
                    };
                    // Stash the instantiated output on the fn-type so call
                    // argument/return checking sees the right type.
                    self.ctx.register_fn_sig(
                        fn_id,
                        FnSig {
                            inputs: sig.inputs,
                            output,
                            c_variadic: sig.c_variadic,
                            unsafety: sig.unsafety,
                            abi: sig.abi,
                        },
                    );
                    return (thir_expr, fn_ty);
                }

                // 2c.1 User-declared inherent associated function
                //      `Type::method` (`S::new()`, `OO::with_capacity(..)`).
                //      Method-call syntax (`recv.method()`) resolves by
                //      scanning the HIR impl blocks (see
                //      `resolve_method_call`); path syntax must do the same,
                //      otherwise `OO::new()` falls through to
                //      "unresolved value path" — `<error>` — and any chained
                //      `.set(..)` on the result fails with "no method". Fixed
                //      for inherent impls only; trait-provided associated
                //      functions use `<Type as Trait>::method`, handled by the
                //      trait-path branch below.
                for hir_item in self.hir.items.iter() {
                    let glyim_hir::ItemKind::Impl(impl_item) = &hir_item.kind else {
                        continue;
                    };
                    if impl_item.trait_ref.is_some() {
                        continue; // inherent only
                    }
                    // Does this impl's Self resolve to the same ADT?
                    let empty: rustc_hash::FxHashMap<Name, Ty> = rustc_hash::FxHashMap::default();
                    let self_ty = crate::tyconv::resolve_type_ref(
                        self.ctx,
                        self.infer,
                        self.def_map,
                        &mut Vec::new(),
                        &impl_item.self_ty,
                        &empty,
                        span,
                    );
                    let self_adt = match self.ctx.ty_kind(self_ty) {
                        glyim_type::TyKind::Adt(id, _) => *id,
                        _ => continue,
                    };
                    if self_adt != adt_id {
                        continue;
                    }
                    for m in &impl_item.methods {
                        if m.name != last_seg.name {
                            continue;
                        }
                        let Some(body_id) = m.body else { continue };
                        // The id was assigned up front by
                        // `pre_allocate_impl_method_ids`, which runs before
                        // *any* body check. That makes this lookup succeed
                        // even when the callee's `impl` block is declared
                        // later in source order than the body being checked
                        // (io.g: `Error::last_os_error` calls
                        // `ErrorKind::from_raw_os_error`, but `impl ErrorKind`
                        // comes after `impl Error`).
                        let Some(local) = self.body_owner_map.get(&body_id).copied() else {
                            continue;
                        };
                        let fn_def_id = FnDefId::from_usize(local.index());
                        // Instantiate the impl's own generic params (e.g.
                        // `impl<T> OO<T>`) with fresh inference vars, then
                        // substitute them through the method's signature so
                        // `OO::<T>::new() -> OO<T>` becomes `-> OO<?fresh>`.
                        let mut subst: rustc_hash::FxHashMap<u32, GenericArg> =
                            rustc_hash::FxHashMap::default();
                        for (impl_param_idx, _gp) in impl_item.generic_params.iter().enumerate() {
                            let v = self.infer.new_ty_var(self.ctx);
                            let fresh = self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)));
                            subst.insert(impl_param_idx as u32, GenericArg::Ty(fresh));
                        }
                        // Plus the receiver's own substitution (if any).
                        if let glyim_type::TyKind::Adt(_, s) = self.ctx.ty_kind(adt_ty) {
                            for (i, a) in self.ctx.substitution_args(*s).iter().enumerate() {
                                subst.entry(i as u32).or_insert_with(|| a.clone());
                            }
                        }
                        // Build the FnDef's substitution from the same
                        // `subst` map that instantiates the signature
                        // below. Using `empty_substs` here was the root
                        // cause of the `MaybeUninit::<T>::new` /
                        // `Vec::<T>::new` codegen ICE: the FnRef carried
                        // `FnDef(id, [])`, so MIR emitted `Fn(id, [])`,
                        // monomorphization enqueued the *generic* body with
                        // `Param(0)` unsubstituted, and `fn_abi_of` panicked
                        // on the still-`Param` slot. With the arity-correct
                        // substitution the call site's unification pins the
                        // fresh vars (or the `Call` wrapper's argument-derived
                        // `subst` layers over them), and mono enqueues the
                        // concrete instance.
                        let arity = subst.keys().copied().max().map_or(0, |k| k as usize + 1);
                        let subst_args: Vec<GenericArg> = (0..arity)
                            .map(|i| {
                                subst
                                    .get(&(i as u32))
                                    .cloned()
                                    .unwrap_or_else(|| GenericArg::Ty(self.ctx.unknown_ty()))
                            })
                            .collect();
                        let fn_substs = self.ctx.intern_substitution(subst_args);
                        let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, fn_substs));
                        // Re-register the sig with the substituted param types
                        // so call-argument checking sees concrete expected
                        // types (mirrors the builtin branch above).
                        //
                        // Never install a template that still carries fresh
                        // inference variables: `subst_ty` only rewrites
                        // `Param`s, so the vars would stick in the global
                        // signature and no later call could align its own
                        // `FnDef` substitution with it (the `Rc::new` /
                        // `strong_count` path enqueued a `[UNKNOWN]` subst
                        // that ICEd in `fn_abi_of`). Keep the generic `Param`
                        // template when the parameters are not concrete; the
                        // call site derives its per-call substitution from the
                        // arguments instead.
                        if let Some(sig) = self.ctx.fn_sig(fn_def_id).cloned() {
                            let raw_inputs: Vec<GenericArg> =
                                self.ctx.substitution_args(sig.inputs).to_vec();
                            let mut inputs: Vec<GenericArg> = Vec::with_capacity(raw_inputs.len());
                            for a in raw_inputs {
                                match a {
                                    GenericArg::Ty(t) => {
                                        inputs.push(GenericArg::Ty(self.ctx.subst_ty(t, &subst)));
                                    }
                                    other => inputs.push(other),
                                }
                            }
                            let all_concrete = inputs.iter().all(|a| match a {
                                GenericArg::Ty(t) => !ty_contains_infer(self.ctx, *t),
                                _ => true,
                            });
                            if all_concrete {
                                let inputs = self.ctx.intern_substitution(inputs);
                                let output = self.ctx.subst_ty(sig.output, &subst);
                                self.ctx.register_fn_sig(
                                    fn_def_id,
                                    FnSig {
                                        inputs,
                                        output,
                                        c_variadic: sig.c_variadic,
                                        unsafety: sig.unsafety,
                                        abi: sig.abi,
                                    },
                                );
                            }
                        }
                        let thir_expr = thir::Expr {
                            kind: thir::ExprKind::FnRef(fn_def_id),
                            ty: fn_ty,
                            span,
                        };
                        return (thir_expr, fn_ty);
                    }
                }
            }
        }

        // 2a. Enum variant referenced as a 2-segment path
        //     (`ErrorKind::InvalidData`). Resolve the enum segment first
        //     (builtin-aware `resolve_name_to_adt_ty`), then match the
        //     variant by name.
        if path.segments.len() == 2 {
            let enum_path = glyim_hir::Path {
                segments: vec![glyim_hir::PathSegment {
                    name: path.segments[0].name,
                    generic_args: None,
                }],
                kind: glyim_core::path::PathKind::Plain,
            };
            let enum_ty_resolved = crate::tyconv::resolve_name_to_adt_ty(
                self.ctx,
                self.infer,
                self.def_map,
                &mut Vec::new(),
                &enum_path,
                &rustc_hash::FxHashMap::default(),
                span,
            );
            if let Some(adt_id) = enum_ty_resolved.and_then(|ty| {
                if let glyim_type::TyKind::Adt(id, _) = self.ctx.ty_kind(ty) {
                    Some(*id)
                } else {
                    None
                }
            }) {
                let variant_idx = self
                    .ctx
                    .adt_def(adt_id)
                    .and_then(|def| {
                        def.variants
                            .iter()
                            .position(|v| v.name == path.segments[1].name)
                    })
                    .map(|i| glyim_core::def_id::VariantIdx::from_usize(i));
                if let Some(variant_idx) = variant_idx {
                    // §3.5.24 Bug B: same turbofish forwarding as the
                    // fallback branch above.
                    return self.variant_expr(
                        adt_id,
                        variant_idx,
                        span,
                        path.segments[0].generic_args.as_deref(),
                    );
                }
            }
        }

        // 2b. Trait-method path `Trait::method`. The first segment resolves to
        //     a trait definition; the second is a method name. The concrete
        //     impl is selected by the receiver type at the `Call` site
        //     (static dispatch) — see `check_expr`'s `Call` handling. The
        //     resolution happens there, so here we only need to avoid emitting
        //     a dangling node; return a benign `Err` (the call site either
        //     rewrites the callee to a concrete `FnRef` or reports the error).
        if path.segments.len() == 2 {
            let trait_path = glyim_hir::Path {
                segments: vec![glyim_hir::PathSegment {
                    name: path.segments[0].name,
                    generic_args: None,
                }],
                kind: path.kind,
            };
            // `resolve_path_to_trait_def_id` has a permissive fallback
            // that matches type names too; only a *real* trait as the
            // first segment belongs to this arm. Type-first paths
            // (`S::default`) fall through to the assoc-fn resolution.
            let first_seg_name = path.segments[0].name;
            let precise_trait = self
                .ctx
                .trait_by_name
                .get(&first_seg_name)
                .and_then(|tid| self.ctx.trait_def(*tid))
                .is_some();
            if precise_trait
                && crate::tyconv::resolve_path_to_trait_def_id(
                    self.def_map,
                    self.ctx,
                    &trait_path,
                    span,
                )
                .is_some()
            {
                // The first segment is a *trait*: a path like `T::f` that is
                // not a call has no receiver to dispatch on, so it is a hard
                // error. The `Call` arm sets `in_callee_position` while
                // checking a callee; only the value case (e.g.
                // `let x = T::f;`) is diagnosed. Without this the benign
                // error node survived to codegen and ICEd with "Attempted to
                // lower TyKind::Error".
                //
                // NOTE: this arm is only reached when the first segment is a
                // registered trait. Paths whose first segment is a *type*
                // (`MetadataRaw::default`, an assoc fn provided by a trait
                // impl) are handled by the assoc-fn arms above/below; the
                // permissive `resolve_path_to_trait_def_id` fallback would
                // otherwise misclassify them. `trait_by_name` is the precise
                // "is this name a trait" check.
                let first_seg = path.segments[0].name;
                let first_is_trait = self
                    .ctx
                    .trait_by_name
                    .get(&first_seg)
                    .and_then(|tid| self.ctx.trait_def(*tid))
                    .is_some();
                // CT-2 M3.4: when the diagnostic fires, its token rides in
                // the returned type; without a diagnostic the shape is the
                // tokenless unknown fill.
                let minted = if !self.in_callee_position && first_is_trait {
                    emit_diag(
                        self.diagnostics,
                        GlyimDiagnostic::type_error(
                            span,
                            format!(
                                "trait method `{}` cannot be used as a value without \
                                 a receiver",
                                self.ctx.name_str(path.segments[1].name),
                            ),
                        ),
                    )
                } else {
                    None
                };
                let ty = match minted {
                    Some(token) => self.error_ty_from(token),
                    None => self.ctx.unknown_ty(),
                };
                return (thir::Expr::err(span), ty);
            }
        }

        // 3. Type-namespace resolution. A path that resolves to a *type* may
        //    still be a value expression when it names a unit struct: in Rust
        //    `let d = Dog;` is a value of type `Dog` for `struct Dog;` (a
        //    zero-field ADT). Treat such a path as a field-less struct literal.
        //    (Structs with fields must use `Dog { .. }`, handled in
        //    `check_expr` via `Expr::Struct`.)
        if let Some((type_local, _vis)) = resolved.types {
            let adt_id = AdtId::from_usize(type_local.index());
            let is_unit_struct = self
                .ctx
                .adt_def(adt_id)
                .is_some_and(|def| def.fields.is_empty());
            if is_unit_struct {
                // A generic unit struct (`struct P<T>;`, `PhantomData<T>`) is
                // still written *without* its arguments at value position —
                // `_m: PhantomData`. Emitting a 0-arg substitution for a
                // 1-param ADT triggered "mismatched type argument counts" in
                // `Mutex { _marker: PhantomData }`. Fill in one fresh
                // inference var per declared generic param (mirroring the
                // `else` branch of `resolve_name_to_adt_ty`).
                let arity = self.ctx.adt_generic_arity(adt_id);
                let mut substs: Vec<GenericArg> = Vec::with_capacity(arity);
                for _ in 0..arity {
                    let v = self.infer.new_ty_var(self.ctx);
                    substs.push(GenericArg::Ty(
                        self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v))),
                    ));
                }
                let substs = self.ctx.intern_substitution(substs);
                let adt_ty = self.ctx.mk_ty(TyKind::Adt(adt_id, substs));
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::Struct {
                        adt_id,
                        variant_idx: 0,
                        fields: Vec::new(),
                        spread: None,
                    },
                    ty: adt_ty,
                    span,
                };
                return (thir_expr, adt_ty);
            }
        }

        // Builtin unit-struct fallback: names like `PhantomData` are registered
        // in the *type context* (TyCtxMut) but NOT in the def-map's type
        // namespace (they never appear in the source syntax), so the def-map
        // resolver above misses them. When a bare name resolves through the type
        // context to a builtin unit struct, treat it as a unit-struct literal
        // (mirroring the user unit-struct handling just above).
        if let Some(name) = path.as_name() {
            let probe = glyim_hir::Path {
                segments: vec![glyim_hir::PathSegment {
                    name,
                    generic_args: None,
                }],
                kind: glyim_core::path::PathKind::Plain,
            };
            let builtin_unit = crate::tyconv::resolve_name_to_adt_ty(
                self.ctx,
                self.infer,
                self.def_map,
                &mut Vec::new(),
                &probe,
                &rustc_hash::FxHashMap::default(),
                span,
            )
            .and_then(|adt_ty| {
                if let glyim_type::TyKind::Adt(adt_id, _) = self.ctx.ty_kind(adt_ty) {
                    let def = self.ctx.adt_def(*adt_id);
                    let is_unit = def.is_some_and(|d| d.fields.is_empty());
                    // `PhantomData` is written as a bare value (`_marker: PhantomData`)
                    // even though it is declared with a `marker: T` field; treat
                    // the builtin zero-sized marker type as a unit value.
                    if is_unit || *adt_id == glyim_core::def_id::AdtId::from_usize(1030) {
                        return Some(*adt_id);
                    }
                }
                None
            });
            if let Some(adt_id) = builtin_unit {
                // Same arity reasoning as the user unit-struct arm above:
                // `PhantomData<T>` at value position carries a fresh
                // inference var for each declared param, not an empty
                // substitution.
                let arity = self.ctx.adt_generic_arity(adt_id);
                let mut substs: Vec<GenericArg> = Vec::with_capacity(arity);
                for _ in 0..arity {
                    let v = self.infer.new_ty_var(self.ctx);
                    substs.push(GenericArg::Ty(
                        self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v))),
                    ));
                }
                let substs = self.ctx.intern_substitution(substs);
                let adt_ty = self.ctx.mk_ty(TyKind::Adt(adt_id, substs));
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::Struct {
                        adt_id,
                        variant_idx: 0,
                        fields: Vec::new(),
                        spread: None,
                    },
                    ty: adt_ty,
                    span,
                };
                return (thir_expr, adt_ty);
            }
        }

        // 2c. Trait associated fn written on a concrete type
        //     (`i32::default()`): resolve the type segment, then find any
        //     trait implemented for it that provides the method name.
        if path.segments.len() == 2
            && let Some(type_name) = Some(path.segments[0].name)
        {
            let type_path = glyim_hir::Path {
                segments: vec![glyim_hir::PathSegment {
                    name: type_name,
                    generic_args: None,
                }],
                kind: glyim_core::path::PathKind::Plain,
            };
            let ty = crate::tyconv::resolve_type_ref(
                self.ctx,
                self.infer,
                self.def_map,
                self.diagnostics,
                &glyim_hir::TypeRef::Path(type_path),
                &self.param_map,
                span,
            );
            if !self.ctx.is_unresolved(ty)
                && let Some(fn_def_id) = self.ctx.trait_method_by_self_ty(ty, path.segments[1].name)
            {
                // Pin `Self` to the resolved type: the trait method's
                // signature is written in terms of `Self` (`fn default()
                // -> Self`), so an empty substitution leaves the result
                // unsubstituted (an error type at zonk).
                let substs = self.ctx.intern_substitution(vec![GenericArg::Ty(ty)]);
                let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, substs));
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::FnRef(fn_def_id),
                    ty: fn_ty,
                    span,
                };
                return (thir_expr, fn_ty);
            }
        }

        // Type-namespace resolution (ADTs, traits) is not a value expression;
        //    fall through to the unresolved-name diagnostic.
        // CT-2 M3.4: emit + carry whichever diagnostic fired.
        let minted = if let Some(name) = path.as_name() {
            emit_diag(
                self.diagnostics,
                GlyimDiagnostic::type_error(
                    span,
                    format!("unresolved name `{}`", self.ctx.name_str(name)),
                ),
            )
        } else {
            emit_diag(
                self.diagnostics,
                GlyimDiagnostic::type_error(span, "unresolved value path".to_string()),
            )
        };
        let ty = match minted {
            Some(token) => self.error_ty_from(token),
            None => self.ctx.unknown_ty(),
        };
        (thir::Expr::err(span), ty)
    }

    /// Build a THIR expression node (and its type) for an enum variant value:
    /// a `VariantCtor` of function type for data-carrying variants (`Ok(x)`),
    /// or a `VariantRef` of the enum type for unit variants (`None`). The enum
    /// is instantiated with one fresh inference variable per generic parameter
    /// so downstream unification can pin the concrete type.
    /// §3.5.24 Bug B: `explicit_args` carries the turbofish type
    /// arguments from the enum path segment (`Option::<i32>::None` →
    /// `Some([i32])`). When provided and the corresponding argument
    /// resolves, it seeds that generic parameter's substitution slot
    /// instead of a fresh inference var. `None` preserves the previous
    /// behaviour (fresh infer vars, later unified from context).
    ///
    /// Before this, the caller-side turbofish was resolved and then
    /// thrown away here: `variant_expr` unconditionally allocated fresh
    /// vars, so `Option::<i32>::None` came out as `Adt(1010, <?X>)` and
    /// LLVM lowering saw `Adt(1010, <error>)`.
    fn variant_expr(
        &mut self,
        adt_id: AdtId,
        variant_idx: glyim_core::def_id::VariantIdx,
        span: Span,
        explicit_args: Option<&[glyim_hir::TypeRef]>,
    ) -> (thir::Expr, Ty) {
        if super::check_expr::dbg_flags::vexpr() {
            eprintln!(
                "[VEXPR] adt_id={:?} variant_idx={:?} explicit_args={}",
                adt_id,
                variant_idx,
                explicit_args.map_or(0, <[glyim_hir::TypeRef]>::len)
            );
        }
        let arity = self.ctx.adt_generic_arity(adt_id);
        let substs: Vec<GenericArg> = (0..arity)
            .map(|i| {
                let resolved = explicit_args.and_then(|args| args.get(i)).map(|ty_ref| {
                    crate::tyconv::resolve_type_ref(
                        self.ctx,
                        self.infer,
                        self.def_map,
                        self.diagnostics,
                        ty_ref,
                        &self.param_map,
                        span,
                    )
                });
                match resolved {
                    // CT-2 M3.4: unresolved written arg -> fresh infer var.
                    Some(t) if !self.ctx.is_unresolved(t) => GenericArg::Ty(t),
                    _ => {
                        let var = self.infer.new_ty_var(self.ctx);
                        GenericArg::Ty(self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var))))
                    }
                }
            })
            .collect();
        let substs = self.ctx.intern_substitution(substs);
        let enum_ty = self.ctx.mk_ty(TyKind::Adt(adt_id, substs));
        let has_fields = self
            .ctx
            .adt_def(adt_id)
            .and_then(|def| def.variants.get(variant_idx.index()))
            .is_some_and(|v| !v.fields.is_empty());
        if has_fields {
            let ctor_fn_def_id = self.ctx.alloc_variant_ctor_fn_def_id();
            // Substitute the variant's DECLARED field types (which carry
            // the enum's rigid `Param(i)`) through the SAME fresh vars
            // `substs`/`enum_ty` above use. Registering the raw
            // `Param(0)` input alongside an `Adt(id, [Infer(X)])` output
            // leaves the input and output referencing DIFFERENT vars: the
            // arg-unify records a subst for the rigid `Param`, but the
            // output's `X` is never bound, so `let b = Some(8)` declares
            // `b` as `Adt1010<<error>>`. Sharing the vars makes the
            // registration idempotent with `check_path`'s (which already
            // substitutes) and stops this path from clobbering it.
            let mut subst_map: rustc_hash::FxHashMap<u32, GenericArg> =
                rustc_hash::FxHashMap::default();
            for (i, a) in self.ctx.substitution_args(substs).iter().enumerate() {
                if let GenericArg::Ty(t) = a {
                    subst_map.insert(i as u32, GenericArg::Ty(*t));
                }
            }
            let declared: Vec<Ty> = self
                .ctx
                .adt_def(adt_id)
                .and_then(|def| def.variants.get(variant_idx.index()))
                .map(|v| v.fields.iter().map(|f| f.ty).collect())
                .unwrap_or_default();
            let field_tys: Vec<Ty> = declared
                .iter()
                .map(|t| self.ctx.subst_ty(*t, &subst_map))
                .collect();
            let inputs = self
                .ctx
                .intern_substitution(field_tys.iter().map(|t| GenericArg::Ty(*t)).collect());
            self.ctx.register_fn_sig(
                ctor_fn_def_id,
                FnSig {
                    inputs,
                    output: enum_ty,
                    c_variadic: false,
                    unsafety: glyim_core::primitives::Safety::Safe,
                    abi: glyim_core::primitives::Abi::Glyim,
                },
            );
            let fn_ty = self.ctx.mk_ty(TyKind::FnDef(ctor_fn_def_id, substs));
            let thir_expr = thir::Expr {
                kind: thir::ExprKind::VariantCtor {
                    adt_id,
                    variant_idx,
                },
                ty: fn_ty,
                span,
            };
            return (thir_expr, fn_ty);
        }
        let thir_expr = thir::Expr {
            kind: thir::ExprKind::VariantRef(adt_id, variant_idx),
            ty: enum_ty,
            span,
        };
        (thir_expr, enum_ty)
    }

    pub fn instantiate_fn_sig(&mut self, def_id: FnDefId, span: Span) -> Ty {
        // The function's signature was registered in the type context during
        // crate type-checking (see `register_fn_sig`). Prefer that source of
        // truth for the return type; fall back to scanning HIR items only when
        // no signature was registered (e.g. builtins).
        if let Some(sig) = self.ctx.fn_sig(def_id) {
            return sig.output;
        }
        for (_id, item) in self.hir.items.iter_enumerated() {
            if let glyim_hir::ItemKind::Fn(fn_item) = &item.kind {
                if let Some(return_ty_ref) = &fn_item.return_ty {
                    let param_map = rustc_hash::FxHashMap::default();
                    return crate::tyconv::resolve_type_ref(
                        self.ctx,
                        self.infer,
                        self.def_map,
                        self.diagnostics,
                        return_ty_ref,
                        &param_map,
                        span,
                    );
                }
                return Ty::UNIT;
            }
        }
        self.fresh_infer_ty()
    }
}

pub fn literal_ty(ctx: &mut TyCtxMut, infer: &mut InferenceTable, lit: &Literal) -> Ty {
    match lit {
        // Unsuffixed integer literals are integral inference variables (Rust
        // semantics): they unify with whatever integer type the context
        // expects (i32, i64, isize, u8, usize, …) and only default to `i32`
        // when left fully unconstrained. The parser tags unsuffixed literals as
        // `Some(IntTy::I32)` (the default), so we must treat `Some(I32)` /
        // `Some(Isize)` as inference vars too — only explicitly-suffixed
        // non-default hints stay concrete.
        // T180-PATCHED [TCK-30]: only *unsuffixed* literals (`None`) are
        // inference variables. An explicit `i32`/`isize` suffix is a hard
        // annotation (matching Rust's semantics), so `5i32` cannot be
        // silently unified with `u64` or any other integer type. The HIR
        // emits `None` for literals with no suffix and `Some(hint)` only
        // for a real suffix, so this arm is unambiguous.
        Literal::Int(_, None) => {
            let var = infer.new_int_var(ctx);
            ctx.mk_ty(TyKind::Infer(InferVar::Int(var)))
        }
        Literal::Int(_, Some(hint)) => ctx.mk_ty(TyKind::Int(*hint)),
        Literal::Uint(_, Some(hint)) => ctx.mk_ty(TyKind::Uint(*hint)),
        // Unsuffixed unsigned literals (parser default) also infer; explicit
        // suffixes stay concrete above.
        Literal::Uint(_, None) => {
            let var = infer.new_int_var(ctx);
            ctx.mk_ty(TyKind::Infer(InferVar::Int(var)))
        }
        // Script 347: unsuffixed float literals are float inference
        // variables (mirroring the Int/Isize arm above). HIR lowering
        // currently hard-codes every float literal as `FloatTy::F64` — even
        // ones written `0.0` with no suffix, or `0.0` in a context that
        // expects `f32` — so `impl Default for f32 { fn default() -> Self
        // { 0.0 } }` typed the literal as `f64` and reported
        // "mismatched types: f64 vs f32".
        //
        // Treat `F64`-tagged literals as infer vars; only an explicit
        // `f32` suffix (which HIR lowering would have to preserve — a
        // follow-up) stays concrete. Unconstrained literals default to
        // `f64` during inference finalization.
        Literal::Float(_, glyim_core::primitives::FloatTy::F64) => {
            let var = infer.new_float_var(ctx);
            ctx.mk_ty(TyKind::Infer(InferVar::Float(var)))
        }
        Literal::Float(_, ft) => ctx.mk_ty(TyKind::Float(*ft)),
        Literal::Bool(_) => Ty::BOOL,
        Literal::Char(_) => ctx.mk_ty(TyKind::Char),
        Literal::String(_) => ctx.mk_ty(TyKind::String),
        Literal::Unit => Ty::UNIT,
    }
}

/// Resolve a primitive associated constant (`i32::MAX`, `u8::MIN`,
/// `f64::INFINITY`, …) to its concrete type and THIR literal value.
///
/// Returns `None` for non-primitive type names, unknown associated names and
/// primitives without `MAX`/`MIN` (e.g. `bool`). The value is materialized
/// here (rather than left as a placeholder `0`) so it flows through MIR
/// lowering and const-eval unchanged.
///
/// `usize`/`isize` use the target pointer width. The type checker has no
/// `TargetInfo` handle, and the default target is 64-bit
/// (`glyim_core::primitives::TargetInfo::default`), so 64 bits is used.
fn primitive_assoc_const(
    ctx: &mut TyCtxMut,
    ty_name: &str,
    assoc: &str,
) -> Option<(Ty, thir::Literal)> {
    use glyim_core::primitives::{FloatTy, IntTy, UintTy};
    const PTR_BITS: u32 = 64;
    match ty_name {
        "i8" => signed_assoc(ctx, IntTy::I8, 8, assoc),
        "i16" => signed_assoc(ctx, IntTy::I16, 16, assoc),
        "i32" => signed_assoc(ctx, IntTy::I32, 32, assoc),
        "i64" => signed_assoc(ctx, IntTy::I64, 64, assoc),
        "i128" => signed_assoc(ctx, IntTy::I128, 128, assoc),
        "isize" => signed_assoc(ctx, IntTy::Isize, PTR_BITS, assoc),
        "u8" => unsigned_assoc(ctx, UintTy::U8, 8, assoc),
        "u16" => unsigned_assoc(ctx, UintTy::U16, 16, assoc),
        "u32" => unsigned_assoc(ctx, UintTy::U32, 32, assoc),
        "u64" => unsigned_assoc(ctx, UintTy::U64, 64, assoc),
        "u128" => unsigned_assoc(ctx, UintTy::U128, 128, assoc),
        "usize" => unsigned_assoc(ctx, UintTy::Usize, PTR_BITS, assoc),
        "f32" => float_assoc(ctx, FloatTy::F32, assoc),
        "f64" => float_assoc(ctx, FloatTy::F64, assoc),
        _ => None,
    }
}

/// `MAX`/`MIN` for a signed primitive of `bits` width.
///
/// Computed by arithmetic-shifting the `i128` extremes so the `i128` case
/// needs no special handling and never overflows (`1i128 << 127` would).
fn signed_assoc(
    ctx: &mut TyCtxMut,
    ty: glyim_core::primitives::IntTy,
    bits: u32,
    assoc: &str,
) -> Option<(Ty, thir::Literal)> {
    let shift = 128 - bits;
    let value = match assoc {
        "MAX" => i128::MAX >> shift,
        "MIN" => i128::MIN >> shift,
        _ => return None,
    };
    Some((
        ctx.mk_ty(TyKind::Int(ty)),
        thir::Literal::Int(value, Some(ty)),
    ))
}

/// `MAX`/`MIN` for an unsigned primitive of `bits` width.
fn unsigned_assoc(
    ctx: &mut TyCtxMut,
    ty: glyim_core::primitives::UintTy,
    bits: u32,
    assoc: &str,
) -> Option<(Ty, thir::Literal)> {
    let value = match assoc {
        "MAX" => u128::MAX >> (128 - bits),
        "MIN" => 0,
        _ => return None,
    };
    Some((
        ctx.mk_ty(TyKind::Uint(ty)),
        thir::Literal::Uint(value, Some(ty)),
    ))
}

/// `MAX`/`MIN`/`INFINITY`/`NEG_INFINITY`/`NAN` for a float primitive.
fn float_assoc(
    ctx: &mut TyCtxMut,
    ty: glyim_core::primitives::FloatTy,
    assoc: &str,
) -> Option<(Ty, thir::Literal)> {
    use glyim_core::primitives::FloatTy;
    let bits: u64 = match (ty, assoc) {
        (FloatTy::F32, "MAX") => 0x7f7f_ffff,
        (FloatTy::F32, "MIN") => 0xff7f_ffff,
        (FloatTy::F32, "INFINITY") => 0x7f80_0000,
        (FloatTy::F32, "NEG_INFINITY") => 0xff80_0000,
        (FloatTy::F32, "NAN") => 0x7fc0_0000,
        (FloatTy::F64, "MAX") => 0x7fef_ffff_ffff_ffff,
        (FloatTy::F64, "MIN") => 0xffef_ffff_ffff_ffff,
        (FloatTy::F64, "INFINITY") => 0x7ff0_0000_0000_0000,
        (FloatTy::F64, "NEG_INFINITY") => 0xfff0_0000_0000_0000,
        (FloatTy::F64, "NAN") => 0x7ff8_0000_0000_0000,
        _ => return None,
    };
    Some((
        ctx.mk_ty(TyKind::Float(ty)),
        thir::Literal::FloatBits(bits, ty),
    ))
}

pub fn thir_literal(lit: &Literal) -> thir::Literal {
    match lit {
        Literal::Int(val, hint) => thir::Literal::Int(*val, *hint),
        Literal::Uint(val, hint) => thir::Literal::Uint(*val, *hint),
        Literal::Float(bits, ft) => thir::Literal::FloatBits(*bits, *ft),
        Literal::Bool(b) => thir::Literal::Bool(*b),
        Literal::Char(c) => thir::Literal::Char(*c),
        Literal::String(name) => thir::Literal::String(*name),
        Literal::Unit => thir::Literal::Unit,
    }
}

fn ty_contains_infer(ctx: &glyim_type::TyCtxMut, ty: Ty) -> bool {
    match ctx.ty_kind(ty) {
        TyKind::Infer(_) => true,
        TyKind::Adt(_, substs) | TyKind::Tuple(substs) => {
            ctx.substitution_args(*substs).iter().any(|a| match a {
                GenericArg::Ty(t) => ty_contains_infer(ctx, *t),
                _ => false,
            })
        }
        TyKind::Ref(_, inner, _)
        | TyKind::RawPtr(inner, _)
        | TyKind::Slice(inner)
        | TyKind::Array(inner, _) => ty_contains_infer(ctx, *inner),
        _ => false,
    }
}

#[cfg(test)]
mod mutation_tests {
    use super::*;
    use glyim_core::primitives::{FloatTy, IntTy, UintTy};
    use glyim_type::{Const, ConstKind, GenericArg, ParamTy, Region, Ty, TyCtxMut, TyKind};

    fn ctx() -> TyCtxMut {
        TyCtxMut::new(glyim_core::Interner::default())
    }

    fn param(ctx: &mut TyCtxMut, index: u32) -> Ty {
        let name = glyim_core::interner::Interner::default().intern("T");
        ctx.mk_ty(TyKind::Param(ParamTy { index, name }))
    }

    #[test]
    fn signed_and_unsigned_assoc_consts_for_every_primitive() {
        let mut ctx = ctx();
        let signed = [
            ("i8", IntTy::I8, 127i128, -128i128),
            ("i16", IntTy::I16, 32767, -32768),
            ("i32", IntTy::I32, 2147483647, -2147483648),
            (
                "i64",
                IntTy::I64,
                i128::from(i64::MAX),
                i128::from(i64::MIN),
            ),
            ("i128", IntTy::I128, i128::MAX, i128::MIN),
            (
                "isize",
                IntTy::Isize,
                i128::from(i64::MAX),
                i128::from(i64::MIN),
            ),
        ];
        for (name, kind, max, min) in signed {
            let (ty, lit) = primitive_assoc_const(&mut ctx, name, "MAX").expect("MAX resolves");
            assert_eq!(ctx.ty_kind(ty), &TyKind::Int(kind), "{name} MAX type");
            assert!(
                matches!(lit, thir::Literal::Int(v, Some(k)) if v == max && k == kind),
                "{name} MAX"
            );
            let (_ty, lit) = primitive_assoc_const(&mut ctx, name, "MIN").expect("MIN resolves");
            assert!(
                matches!(lit, thir::Literal::Int(v, Some(k)) if v == min && k == kind),
                "{name} MIN"
            );
            assert!(primitive_assoc_const(&mut ctx, name, "NOPE").is_none());
        }
        let unsigned = [
            ("u8", UintTy::U8, u128::from(u8::MAX)),
            ("u16", UintTy::U16, u128::from(u16::MAX)),
            ("u32", UintTy::U32, u128::from(u32::MAX)),
            ("u64", UintTy::U64, u128::from(u64::MAX)),
            ("u128", UintTy::U128, u128::MAX),
            ("usize", UintTy::Usize, u128::from(u64::MAX)),
        ];
        for (name, kind, max) in unsigned {
            let (ty, lit) = primitive_assoc_const(&mut ctx, name, "MAX").expect("MAX resolves");
            assert_eq!(ctx.ty_kind(ty), &TyKind::Uint(kind), "{name} MAX type");
            assert!(
                matches!(lit, thir::Literal::Uint(v, Some(k)) if v == max && k == kind),
                "{name} MAX"
            );
            let (_ty, lit) = primitive_assoc_const(&mut ctx, name, "MIN").expect("MIN resolves");
            assert!(
                matches!(lit, thir::Literal::Uint(0, Some(k)) if k == kind),
                "{name} MIN"
            );
            assert!(primitive_assoc_const(&mut ctx, name, "NOPE").is_none());
        }
    }

    #[test]
    fn float_assoc_consts_for_both_widths() {
        let mut ctx = ctx();
        let cases = [
            ("f32", FloatTy::F32, "MAX", 0x7f7f_ffffu64),
            ("f32", FloatTy::F32, "MIN", 0xff7f_ffff),
            ("f32", FloatTy::F32, "INFINITY", 0x7f80_0000),
            ("f32", FloatTy::F32, "NEG_INFINITY", 0xff80_0000),
            ("f32", FloatTy::F32, "NAN", 0x7fc0_0000),
            ("f64", FloatTy::F64, "MAX", 0x7fef_ffff_ffff_ffff),
            ("f64", FloatTy::F64, "MIN", 0xffef_ffff_ffff_ffff),
            ("f64", FloatTy::F64, "INFINITY", 0x7ff0_0000_0000_0000),
            ("f64", FloatTy::F64, "NEG_INFINITY", 0xfff0_0000_0000_0000),
            ("f64", FloatTy::F64, "NAN", 0x7ff8_0000_0000_0000),
        ];
        for (name, kind, assoc, bits) in cases {
            let (ty, lit) = primitive_assoc_const(&mut ctx, name, assoc).expect("assoc resolves");
            assert_eq!(ctx.ty_kind(ty), &TyKind::Float(kind));
            assert!(matches!(lit, thir::Literal::FloatBits(b, k) if b == bits && k == kind));
        }
        assert!(primitive_assoc_const(&mut ctx, "f32", "NOPE").is_none());
        assert!(primitive_assoc_const(&mut ctx, "bool", "MAX").is_none());
        assert!(primitive_assoc_const(&mut ctx, "String", "MAX").is_none());
    }

    #[test]
    fn ty_contains_infer_walks_every_compound_shape() {
        let mut ctx = ctx();
        let var = glyim_solve::InferenceTable::new().new_ty_var(&mut ctx);
        let infer = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
        assert!(ty_contains_infer(&ctx, infer));
        assert!(!ty_contains_infer(&ctx, Ty::I32));
        assert!(!ty_contains_infer(&ctx, Ty::UNIT));
        let ref_infer = ctx.mk_ref(
            Region::Static,
            infer,
            glyim_core::primitives::Mutability::Not,
        );
        assert!(ty_contains_infer(&ctx, ref_infer));
        let slice = ctx.mk_ty(TyKind::Slice(infer));
        assert!(ty_contains_infer(&ctx, slice));
        let array = ctx.mk_ty(TyKind::Array(
            infer,
            Const {
                kind: ConstKind::Int(2),
                ty: Ty::USIZE,
            },
        ));
        assert!(ty_contains_infer(&ctx, array));
        let ground = ctx.intern_substitution(vec![GenericArg::Ty(Ty::I32)]);
        let ground_tuple = ctx.mk_tuple(ground);
        let empty = ctx.intern_substitution(vec![]);
        let empty_tuple = ctx.mk_tuple(empty);
        let subst = ctx.intern_substitution(vec![GenericArg::Ty(infer)]);
        let tuple = ctx.mk_tuple(subst);
        let adt = ctx.mk_adt(AdtId::from_usize(0), subst);
        assert!(ty_contains_infer(&ctx, tuple));
        assert!(ty_contains_infer(&ctx, adt));
        assert!(!ty_contains_infer(&ctx, ground_tuple));
        assert!(!ty_contains_infer(&ctx, empty_tuple));
    }

    #[test]
    fn collect_ty_param_indices_finds_params_through_every_shape() {
        let mut ctx = ctx();
        let p1 = param(&mut ctx, 1);
        let p2 = param(&mut ctx, 2);
        let mut out = rustc_hash::FxHashSet::default();
        collect_ty_param_indices(&ctx, p1, &mut out);
        assert!(out.contains(&1));
        let mut out = rustc_hash::FxHashSet::default();
        collect_ty_param_indices(&ctx, Ty::I32, &mut out);
        assert!(out.is_empty());
        let ref_p = ctx.mk_ref(Region::Static, p1, glyim_core::primitives::Mutability::Not);
        let raw = ctx.mk_ty(TyKind::RawPtr(p1, glyim_core::primitives::Mutability::Not));
        let slice = ctx.mk_ty(TyKind::Slice(p1));
        let array = ctx.mk_ty(TyKind::Array(
            p1,
            Const {
                kind: ConstKind::Int(4),
                ty: Ty::USIZE,
            },
        ));
        let subst = ctx.intern_substitution(vec![GenericArg::Ty(p1), GenericArg::Ty(p2)]);
        let tuple = ctx.mk_tuple(subst);
        let fn_sig = FnSig {
            inputs: subst,
            output: p1,
            c_variadic: false,
            unsafety: glyim_core::primitives::Safety::Safe,
            abi: glyim_core::primitives::Abi::Glyim,
        };
        let fn_ptr = ctx.mk_fn_ptr(fn_sig);
        let adt = ctx.mk_adt(AdtId::from_usize(0), subst);
        for ty in [ref_p, raw, slice, array, tuple, fn_ptr, adt] {
            let mut out = rustc_hash::FxHashSet::default();
            collect_ty_param_indices(&ctx, ty, &mut out);
            assert!(out.contains(&1), "index 1 must be collected");
        }
        let slice2 = ctx.mk_ty(TyKind::Slice(p2));
        let mut out = rustc_hash::FxHashSet::default();
        collect_ty_param_indices(&ctx, slice2, &mut out);
        assert!(out.contains(&2));
    }
}
