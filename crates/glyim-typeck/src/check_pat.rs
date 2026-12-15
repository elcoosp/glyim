//! Pattern checking logic for `FnCtxt`.

use glyim_core::def_id::AdtId;
use glyim_core::def_id::LocalDefId;
use glyim_core::interner::Name;
use glyim_core::primitives::Mutability;
use glyim_diag::{GlyimDiagnostic, emit_error_diag};
use glyim_hir::{Pat, PatId};
use glyim_span::Span;
use glyim_type::{Ty, TyKind};

use crate::check_body::FnCtxt;
use crate::thir;

impl FnCtxt<'_> {
    /// Collect the names a HIR pattern binds (recursively). Used by the
    /// or-pattern binding-consistency check.
    fn collect_binding_names(
        pats: &glyim_core::arena::IndexVec<PatId, Pat>,
        pat_id: PatId,
        out: &mut rustc_hash::FxHashSet<Name>,
    ) {
        match &pats[pat_id] {
            Pat::Binding {
                name, subpattern, ..
            }
            | Pat::RefBinding {
                name, subpattern, ..
            } => {
                out.insert(*name);
                if let Some(sub) = subpattern {
                    Self::collect_binding_names(pats, *sub, out);
                }
            }
            Pat::Or(sub) => {
                for p in sub {
                    Self::collect_binding_names(pats, *p, out);
                }
            }
            Pat::Struct { fields, .. } => {
                for (_n, p) in fields {
                    Self::collect_binding_names(pats, *p, out);
                }
            }
            Pat::Tuple(elems) => {
                for p in elems {
                    Self::collect_binding_names(pats, *p, out);
                }
            }
            Pat::Slice {
                prefix,
                rest,
                suffix,
            } => {
                for p in prefix.iter().chain(rest.as_ref()).chain(suffix.iter()) {
                    Self::collect_binding_names(pats, *p, out);
                }
            }
            _ => {}
        }
    }

    /// Re-map a `Name` taken from the HIR (valid in `self.hir.interner`) into
    /// the type-checker's interner (`self.ctx().resolver()`). The HIR body and
    /// the `TyCtx` are sometimes built from different `Interner` instances, so
    /// a `Name` id that means `"y"` in one can mean `"x"` in the other.
    /// Resolving through the HIR interner recovers the textual identifier,
    /// which is then interned in the type-checker's interner so lexical
    /// lookups (guard/body `VarRef`s) match the binding.
    pub fn remap_name(&self, name: Name) -> Name {
        let s = self.hir.interner.resolve(name);
        self.ctx.resolver().intern(s)
    }

    /// Bind a HIR pattern into the local environment, returning the
    /// `LocalVarId` of the (first) binding it introduces. Used for closure
    /// parameters, mirroring how `check_pattern` / `let` statements bind
    /// `Pat::Binding` names into `self.env`.
    pub fn bind_pattern(
        &mut self,
        pat_id: PatId,
        ty: Ty,
        _mutability: Mutability,
    ) -> thir::LocalVarId {
        let pat = &self.body.pats[pat_id];
        match pat {
            Pat::Binding { name, .. } => {
                let id = self.env.add_binding(*name, ty);
                thir::LocalVarId::from_usize(id.index())
            }
            Pat::RefBinding {
                name,
                ref_mutability,
                ..
            } => {
                let ref_ty = self
                    .ctx
                    .mk_ref(glyim_type::Region::Erased, ty, *ref_mutability);
                let id = self.env.add_binding(*name, ref_ty);
                thir::LocalVarId::from_usize(id.index())
            }
            _ => {
                let id = self.env.add_binding(self.ctx.resolver().intern("_"), ty);
                thir::LocalVarId::from_usize(id.index())
            }
        }
    }

    /// §3.5.34: verify an ADT-keyed pattern is compatible with the
    /// scrutinee's type. Without this, `match 5 { Option::Some(_) => ... }`
    /// typechecked cleanly and crashed at codegen (MIR projected
    /// Downcast+Field out of an i32; `Place::ty()` refused; Param(0) ICE).
    ///
    /// Returns `true` if compatible or deferred (unresolvable-now),
    /// `false` (with a diagnostic pushed) otherwise.
    fn check_adt_against_scrut(&mut self, adt_id: AdtId, expected_ty: Ty, span: Span) -> bool {
        let base_ty = match self.ctx.ty_kind(expected_ty) {
            TyKind::Ref(_, inner, _) => *inner,
            _ => expected_ty,
        };
        let base_kind = self.ctx.ty_kind(base_ty).clone();
        match &base_kind {
            TyKind::Error(_) | TyKind::Unknown => return true,
            TyKind::Infer(glyim_type::InferVar::Ty(_)) => return true,
            TyKind::Param(_) => return true,
            _ => {}
        }
        if let TyKind::Adt(scrut_adt, _) = &base_kind
            && *scrut_adt == adt_id
        {
            return true;
        }
        let pat_name = self.ctx.adt_name_for_id(adt_id).map_or_else(
            || format!("{adt_id:?}"),
            |n| self.ctx.name_str(n).to_string(),
        );
        let found = format!("{base_kind:?}");
        self.diagnostics.push(GlyimDiagnostic::type_error(
            span,
            format!(
                "mismatched types: pattern is a variant of `{pat_name}`, but scrutinee is `{found}`"
            ),
        ));
        false
    }

    /// Type-check a pattern, producing the THIR pattern and binding names.
    pub fn check_pattern(&mut self, pat_id: PatId, expected_ty: Ty, span: Span) -> thir::Pattern {
        // PATTERN-SCRUTINEE-RESOLVE: resolve the expected type through the
        // inference table before dispatching on it. `check_expr`'s Match
        // arm passes the scrutinee's *pre-unification* type — for a nested
        // `match a { Some(inner) => match inner { .. } }` the inner match
        // receives `Infer(?T)` (already unified against the outer field's
        // concrete `Option<i32>` in the table, but the local binding still
        // carries the raw `Infer`). Without resolution, the variant-pattern
        // arm below falls through to the `expected_ty` fallback for field
        // types and binds `x: Param(T)` — then the arm body (`x` as an
        // `i32`) fails "mismatched types: T vs i32". Resolving at entry
        // gives every arm the concrete `Option<i32>`.
        let expected_ty = self
            .infer
            .resolve_ty_shallow_preserve_int(self.ctx, expected_ty);
        let pat = &self.body.pats[pat_id];
        match pat {
            Pat::Wild => thir::Pattern::wild(expected_ty, span),
            Pat::RefBinding {
                name,
                mutability,
                ref_mutability,
                subpattern,
            } => {
                // `ref x` / `ref mut x`: the *pattern* still matches the
                // expected place type (`T`), but the binding `x` refers to
                // a reference to that place (`&T` / `&mut T`). Without this
                // arm the `ref` keyword never made it to typeck, so `x`
                // was bound as `T` and `*x` failed with
                // "cannot dereference non-pointer type".
                let ref_ty =
                    self.ctx
                        .mk_ref(glyim_type::Region::Erased, expected_ty, *ref_mutability);
                let ctx_name = self.remap_name(*name);
                let id = self.env.add_binding(*name, ref_ty);
                if ctx_name != *name {
                    self.env.add_alias(ctx_name, id);
                }
                let sub = subpattern
                    .map(|sub_id| Box::new(self.check_pattern(sub_id, expected_ty, span)));
                thir::Pattern {
                    kind: thir::PatternKind::Binding {
                        var_id: thir::LocalVarId::from_usize(id.index()),
                        name: ctx_name,
                        mutability: *mutability,
                        binding_ty: Some(ref_ty),
                        subpattern: sub,
                    },
                    ty: expected_ty,
                    span,
                }
            }
            Pat::Binding {
                name,
                mutability,
                subpattern,
            } => {
                // Re-map the HIR `Name` (valid in `self.hir.interner`) into the
                // type-checker's interner so lexical lookups in the guard/body
                // (which use `self.ctx().resolver()`) resolve against the same
                // identifier. See `CrateHir::interner` for why the two can
                // diverge.
                let ctx_name = self.remap_name(*name);
                // Bind under the ORIGINAL HIR `Name` as the primary key. Later
                // references resolve through `check_path` via `path.as_name()`
                // (the HIR `Name`), so the binding must be reachable under that
                // key too — otherwise `let x = ...; x` fails with "unresolved
                // name `x`" inside impl-method bodies, where the HIR and
                // type-checker interners differ (plain `fn` bodies share one
                // interner, so the bug was hidden there).
                let id = self.env.add_binding(*name, expected_ty);
                if ctx_name != *name {
                    self.env.add_alias(ctx_name, id);
                }
                let sub = subpattern
                    .map(|sub_id| Box::new(self.check_pattern(sub_id, expected_ty, span)));
                thir::Pattern {
                    kind: thir::PatternKind::Binding {
                        var_id: thir::LocalVarId::from_usize(id.index()),
                        name: ctx_name,
                        mutability: *mutability,
                        binding_ty: None,
                        subpattern: sub,
                    },
                    ty: expected_ty,
                    span,
                }
            }
            Pat::Path(path) => {
                // Unit enum-variant pattern, e.g. `None` or `Color::Red`.
                let local = self.resolve_pat_path_local(path);
                if let Some(local) = local {
                    if let Some((enum_local, vidx)) = self.def_map.variant_map.get(&local) {
                        // Script 139: canonicalize the enum's AdtId.
                        let adt_id =
                            crate::canonical_enum_adt_id(self.ctx, self.def_map, *enum_local);
                        if !self.check_adt_against_scrut(adt_id, expected_ty, span) {
                            return thir::Pattern::err(span);
                        }
                        thir::Pattern {
                            kind: thir::PatternKind::Struct {
                                adt_id,
                                variant_idx: vidx.index() as u32,
                                fields: Vec::new(),
                                rest: false,
                            },
                            ty: expected_ty,
                            span,
                        }
                    } else {
                        let label = if let Some(name) = path.as_name() {
                            format!("unsupported path pattern `{}`", self.ctx.name_str(name))
                        } else {
                            "unsupported path pattern".to_string()
                        };
                        self.diagnostics
                            .push(GlyimDiagnostic::type_error(span, label));
                        thir::Pattern::err(span)
                    }
                } else {
                    // Fallback: builtin enums (Option, Result, Poll, etc.) live
                    // only in TyCtxMut, not in the def-map.
                    //
                    // IMPORTANT (glyim-v2 stdlib handoff, Issue 1): the
                    // scope-correct path resolution runs FIRST. Only after it
                    // fails do we fall back to the unscoped bare-name search,
                    // and even that is restricted to the small set of names
                    // the Rust prelude makes bare-accessible and that user
                    // code essentially never redeclares
                    // (`None`/`Some`/`Ok`/`Err`, `Ordering`'s
                    // `Less`/`Equal`/`Greater`). `Poll`'s `Ready`/`Pending`
                    // are deliberately EXCLUDED: `Poll` is not a prelude
                    // item, gets redeclared by user code (see
                    // `nested_async_single_await_compiles`), and
                    // `variant_by_name` searches every registered ADT
                    // (builtin AND user-declared) in unspecified hashmap
                    // order — trying `Ready` there first resolved the bare
                    // pattern against the wrong `Poll` depending on hashmap
                    // iteration order. Qualified `Poll::Ready` still
                    // resolves correctly below via scoped path resolution,
                    // which is unambiguous.
                    if let Some((adt_id, vidx)) =
                        crate::tyconv::resolve_enum_variant_path(self.ctx, self.def_map, path)
                    {
                        if !self.check_adt_against_scrut(adt_id, expected_ty, span) {
                            return thir::Pattern::err(span);
                        }
                        return thir::Pattern {
                            kind: thir::PatternKind::Struct {
                                adt_id,
                                variant_idx: vidx,
                                fields: Vec::new(),
                                rest: false,
                            },
                            ty: expected_ty,
                            span,
                        };
                    }
                    // Restricted unscoped fallback for bare prelude variant
                    // names like `None`, `Some`, `Ok`, `Err`.
                    if let Some(name) = path.as_name() {
                        let bare_name = self.ctx.name_str(name);
                        let bare_safe = matches!(
                            bare_name,
                            "None" | "Some" | "Ok" | "Err" | "Less" | "Equal" | "Greater"
                        );
                        if bare_safe && let Some((adt_id, vidx)) = self.ctx.variant_by_name(name) {
                            if !self.check_adt_against_scrut(adt_id, expected_ty, span) {
                                return thir::Pattern::err(span);
                            }
                            return thir::Pattern {
                                kind: thir::PatternKind::Struct {
                                    adt_id,
                                    variant_idx: vidx.index() as u32,
                                    fields: Vec::new(),
                                    rest: false,
                                },
                                ty: expected_ty,
                                span,
                            };
                        }
                    }
                    // T175-PATCHED-2 [HIRX-6]: a *single-segment*
                    // unresolved path pattern is a legitimate binding
                    // in Rust — e.g. `let Name = x;` or
                    // `match v { A => 1, _ => 0 }` bind a variable,
                    // not a variant/const. The HIR emits
                    // `Pat::Path` for any uppercase-starting
                    // identifier; typeck must not reject it just
                    // because the name doesn't resolve to a real
                    // variant. Fall back to a Binding when the path
                    // is single-segment and Plain-kind.
                    let is_single_segment_plain =
                        matches!(path.kind, glyim_core::path::PathKind::Plain)
                            && path.segments.len() == 1;
                    if is_single_segment_plain && let Some(name) = path.as_name() {
                        let ctx_name = self.remap_name(name);
                        let id = self.env.add_binding(name, expected_ty);
                        if ctx_name != name {
                            self.env.add_alias(ctx_name, id);
                        }
                        return thir::Pattern {
                            kind: thir::PatternKind::Binding {
                                var_id: thir::LocalVarId::from_usize(id.index()),
                                name: ctx_name,
                                mutability: Mutability::Not,
                                binding_ty: None,
                                subpattern: None,
                            },
                            ty: expected_ty,
                            span,
                        };
                    }
                    // Genuinely unresolved (multi-segment or qualified
                    // path). Diagnose.
                    let label = if let Some(name) = path.as_name() {
                        format!("unresolved path pattern `{}`", self.ctx.name_str(name))
                    } else {
                        "unresolved path pattern".to_string()
                    };
                    self.diagnostics
                        .push(GlyimDiagnostic::type_error(span, label));
                    thir::Pattern::err(span)
                }
            }
            Pat::Struct { path, fields, rest } => {
                // The path may name an enum *variant* (data-carrying, e.g.
                // `OptionI32::Some(y)`) or a plain *struct*. The def map
                // registers each variant in the value namespace and provides a
                // reverse map `variant_local -> (enum_local, VariantIdx)`.
                let local = self.resolve_pat_path_local(path);
                let (adt_id, variant_idx, is_variant) = match local {
                    Some(local) => {
                        if let Some((enum_local, vidx)) = self.def_map.variant_map.get(&local) {
                            (
                                crate::canonical_enum_adt_id(self.ctx, self.def_map, *enum_local),
                                vidx.index() as u32,
                                true,
                            )
                        } else {
                            (AdtId::from_usize(local.index()), 0, false)
                        }
                    }
                    None => {
                        // Fallback for HIR-generated enums (e.g. the async
                        // state-machine `FooState` enum synthesized by
                        // `desugar_multi_async_fn`) that have no syntax nodes
                        // and therefore never populate the def-map
                        // `variant_map` / synthetic variant module. Resolve the
                        // `Enum::Variant` path directly against the enum ADT's
                        // variant list by name.
                        if let Some((adt_id, vidx)) =
                            crate::tyconv::resolve_enum_variant_path(self.ctx, self.def_map, path)
                        {
                            (adt_id, vidx, true)
                        } else {
                            let label = if let Some(name) = path.as_name() {
                                format!("unresolved struct `{}`", self.ctx.name_str(name))
                            } else {
                                "unresolved struct path".to_string()
                            };
                            self.diagnostics
                                .push(GlyimDiagnostic::type_error(span, label));
                            return thir::Pattern::err(span);
                        }
                    }
                };
                let adt_def = self.ctx.adt_def(adt_id);
                let adt_known = adt_def.is_some();

                let mut field_pats = Vec::new();
                if is_variant {
                    // P1-C6 (KNOWN_GAPS §3.5.5): variant patterns come in
                    // two flavors that need different field-name resolution:
                    //
                    //   * **Tuple** variant (`E::A(x, y)`): HIR has no field
                    //     names, the pattern is genuinely positional. Use
                    //     `variant.fields[i]` by index — the current
                    //     behavior, correct.
                    //   * **Struct** variant (`E::A { y, x }`): HIR **does**
                    //     carry the field name `(Name, PatId)`, and the
                    //     pattern may appear in any order. Using position `i`
                    //     binds `y` to `variant.fields[0] = x` — wrong name,
                    //     wrong field type. Look up by the pattern's
                    //     source name (remapped HIR → TyCtx interner), then
                    //     find that field's declared index for the type.
                    let (field_names, field_tys, variant_style): (Vec<_>, Vec<_>, _) = match adt_def
                        .as_ref()
                        .and_then(|d| d.variants.get(variant_idx as usize))
                    {
                        Some(variant) => (
                            variant.fields.iter().map(|f| f.name).collect(),
                            variant.fields.iter().map(|f| f.ty).collect(),
                            variant.style,
                        ),
                        None => (
                            Vec::new(),
                            Vec::new(),
                            glyim_type::adt_def::VariantStyle::Unit,
                        ),
                    };
                    let is_struct_style =
                        variant_style == glyim_type::adt_def::VariantStyle::Struct;
                    for (i, (h_field_name, field_pat_id)) in fields.iter().enumerate() {
                        let (field_name, declared_idx) = if is_struct_style {
                            // Struct variant: pattern carries the field name.
                            // Remap HIR Name → TyCtx interner, then find that
                            // name's declared index for the field type.
                            let remapped = self.remap_name(*h_field_name);
                            let di = field_names.iter().position(|n| *n == remapped).unwrap_or(i);
                            (remapped, di)
                        } else {
                            // Tuple variant: positional binding, no source
                            // name available. `variant.fields[i].name` is
                            // empty for tuples; the returned `field_name`
                            // is only used by codegen-lower's name-based
                            // lookup for *struct* variants, so an
                            // unidentifiable placeholder here is harmless.
                            let n = field_names
                                .get(i)
                                .copied()
                                .unwrap_or_else(|| self.ctx.resolver().intern(&format!("_{i}")));
                            (n, i)
                        };
                        // Plan unstub-5 P5: the formal field type (e.g. `T` for
                        // `Poll::Ready(T)`) must be substituted through the
                        // scrutinee's substitution. When matching
                        // `Poll<F::Output>` against `Poll::Ready(v)`, `v` must
                        // get type `F::Output`, not the bare formal `T`.
                        // Peel reference layers off the scrutinee before
                        // reading its ADT substitution: matching
                        // `&Option<String>` with `Option::Some(n)` must still
                        // project `T := String` (previously the `TyKind::Ref`
                        // arm fell to an empty map, so `n` got the rigid
                        // formal `Param(T)` and every method on it failed —
                        // thread.g's `match &name { Some(n) => n.as_ptr() }`
                        // reported "no method `as_ptr`").
                        let (adt_expected, was_ref) = match self.ctx.ty_kind(expected_ty) {
                            TyKind::Ref(_, inner, _) => (*inner, true),
                            _ => (expected_ty, false),
                        };
                        let field_ty = match field_tys.get(declared_idx).copied() {
                            Some(formal) => {
                                let subst = match self.ctx.ty_kind(adt_expected) {
                                    TyKind::Adt(_, sub) => {
                                        let args = self.ctx.substitution_args(*sub);
                                        let mut m = rustc_hash::FxHashMap::default();
                                        for (idx, arg) in args.iter().enumerate() {
                                            if let glyim_type::GenericArg::Ty(t) = arg {
                                                m.insert(
                                                    idx as u32,
                                                    glyim_type::GenericArg::Ty(*t),
                                                );
                                            }
                                        }
                                        m
                                    }
                                    _ => rustc_hash::FxHashMap::default(),
                                };
                                let resolved = self.ctx.subst_ty(formal, &subst);
                                // Rust default binding mode: a binding inside
                                // a pattern matched against `&Enum<..>` has
                                // type `&Field`.
                                if was_ref {
                                    self.ctx.mk_ref(
                                        glyim_type::Region::Erased,
                                        resolved,
                                        glyim_core::primitives::Mutability::Not,
                                    )
                                } else {
                                    resolved
                                }
                            }
                            None => expected_ty,
                        };
                        let field_pat = self.check_pattern(*field_pat_id, field_ty, span);
                        field_pats.push(thir::FieldPat {
                            field: field_name,
                            pattern: field_pat,
                            span,
                        });
                    }
                } else {
                    // T088-PATCHED [TCK-26]: substitute the scrutinee's
                    // generic arguments through the field's declared type,
                    // mirroring the tuple-variant path above. Without this,
                    // `let Wrapper { v } = w` where `w: Wrapper<u64>` bound
                    // `v: Param(T)` (rigid) — every downstream `v == 1u64`
                    // failed spuriously, or unified with an unrelated `T`
                    // elsewhere (Param unifies by index).
                    //
                    // Build the subst map from the scrutinee type, peeling
                    // ref layers off so `&Wrapper<u64>` also works.
                    let subst: rustc_hash::FxHashMap<u32, glyim_type::GenericArg> =
                        match self.ctx.ty_kind(expected_ty) {
                            TyKind::Adt(_, sub) => {
                                let args = self.ctx.substitution_args(*sub);
                                let mut m = rustc_hash::FxHashMap::default();
                                for (idx, arg) in args.iter().enumerate() {
                                    if let glyim_type::GenericArg::Ty(t) = arg {
                                        m.insert(idx as u32, glyim_type::GenericArg::Ty(*t));
                                    }
                                }
                                m
                            }
                            TyKind::Ref(_, inner, _) => match self.ctx.ty_kind(*inner) {
                                TyKind::Adt(_, sub) => {
                                    let args = self.ctx.substitution_args(*sub);
                                    let mut m = rustc_hash::FxHashMap::default();
                                    for (idx, arg) in args.iter().enumerate() {
                                        if let glyim_type::GenericArg::Ty(t) = arg {
                                            m.insert(idx as u32, glyim_type::GenericArg::Ty(*t));
                                        }
                                    }
                                    m
                                }
                                _ => rustc_hash::FxHashMap::default(),
                            },
                            _ => rustc_hash::FxHashMap::default(),
                        };
                    for (field_name, field_pat_id) in fields {
                        let field_ty = if adt_known {
                            let formal = self.lookup_field_ty(adt_id, *field_name, span);
                            if subst.is_empty() {
                                formal
                            } else {
                                self.ctx.subst_ty(formal, &subst)
                            }
                        } else {
                            expected_ty
                        };
                        self.env.add_binding(*field_name, field_ty);
                        let field_pat = self.check_pattern(*field_pat_id, field_ty, span);
                        field_pats.push(thir::FieldPat {
                            field: *field_name,
                            pattern: field_pat,
                            span,
                        });
                    }
                }
                if !self.check_adt_against_scrut(adt_id, expected_ty, span) {
                    return thir::Pattern::err(span);
                }
                thir::Pattern {
                    kind: thir::PatternKind::Struct {
                        adt_id,
                        variant_idx,
                        fields: field_pats,
                        rest: *rest,
                    },
                    ty: expected_ty,
                    span,
                }
            }
            Pat::Tuple(pats) => {
                // Project each element's type from the scrutinee's tuple type
                // when available (e.g. `let (secs, nanos) = match dur { .. };`
                // where the value is `(u64, u32)`). Passing `Ty::ERROR` down
                // (the old behaviour) left every tuple-destructured binding
                // typed `<error>`, so downstream uses (`secs`, `nanos`, …)
                // cascaded into "no method"/"cannot dereference" diagnostics.
                // A `Vec<Option<Ty>>` local collects the projection so the
                // `self.ctx()` borrow from `substitution_args` ends before any
                // `self.fresh_infer_ty()` call (a closure over `self` while
                // that borrow is live is rejected by the borrow checker).
                let projected: Vec<Option<Ty>> = match self.ctx.ty_kind(expected_ty) {
                    TyKind::Tuple(substs) => {
                        let args: Vec<glyim_type::GenericArg> =
                            self.ctx.substitution_args(*substs).to_vec();
                        if args.len() == pats.len() {
                            args.iter()
                                .map(|a| match a {
                                    glyim_type::GenericArg::Ty(t) => Some(*t),
                                    _ => None,
                                })
                                .collect()
                        } else {
                            pats.iter().map(|_| None).collect()
                        }
                    }
                    _ => pats.iter().map(|_| None).collect(),
                };
                let mut thir_pats = Vec::new();
                for (i, &p_id) in pats.iter().enumerate() {
                    let sub_ty = match projected.get(i).copied().flatten() {
                        Some(t) => t,
                        None => self.fresh_infer_ty(),
                    };
                    thir_pats.push(self.check_pattern(p_id, sub_ty, span));
                }
                thir::Pattern {
                    kind: thir::PatternKind::Tuple(thir_pats),
                    ty: expected_ty,
                    span,
                }
            }
            Pat::Literal(lit) => {
                let thir_lit = crate::unify::thir_literal(lit);
                if !self.ctx.is_unresolved(expected_ty) {
                    let lit_ty = crate::unify::literal_ty(self.ctx, self.infer, lit);
                    self.unify(lit_ty, expected_ty, span);
                }
                thir::Pattern {
                    kind: thir::PatternKind::Literal(thir_lit),
                    ty: expected_ty,
                    span,
                }
            }
            Pat::Or(pats) => {
                // Every alternative of an or-pattern must bind the *same set*
                // of names with compatible types (rustc's "variable `x` is not
                // bound in all patterns" check). Without this, a
                // `Result::Ok(x) | Result::Err(_)` arm silently accepted `x`
                // as a binding that only exists on one branch. Collect each
                // alternative's binding names (and the HIR `Name` from the
                // pattern) before recursing so we can diff them.
                let mut alt_bindings: Vec<rustc_hash::FxHashSet<Name>> =
                    Vec::with_capacity(pats.len());
                for p_id in pats {
                    let mut names = rustc_hash::FxHashSet::default();
                    Self::collect_binding_names(&self.body.pats, *p_id, &mut names);
                    alt_bindings.push(names);
                }
                let mut thir_pats = Vec::with_capacity(pats.len());
                let mut first_ty = None;
                for (idx, p_id) in pats.iter().enumerate() {
                    let sub_pat = self.check_pattern(*p_id, expected_ty, span);
                    if first_ty.is_none() {
                        first_ty = Some(sub_pat.ty);
                    } else if let Some(ty) = first_ty {
                        // All alternatives must have the same type
                        self.unify(ty, sub_pat.ty, span);
                    }
                    // Each alternative must bind every name the first
                    // alternative binds (and vice versa) — checked against the
                    // *first* alternative so a single diagnostic per missing
                    // name is emitted.
                    if let Some(first) = alt_bindings.first() {
                        if idx > 0 {
                            for name in first.difference(&alt_bindings[idx]) {
                                self.diagnostics.push(GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "variable `{}` is not bound in all patterns \
                                         of this or-pattern (incompatible patterns)",
                                        self.ctx.name_str(*name)
                                    ),
                                ));
                            }
                            for name in alt_bindings[idx].difference(first) {
                                self.diagnostics.push(GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "variable `{}` is not bound in all patterns \
                                         of this or-pattern (incompatible patterns)",
                                        self.ctx.name_str(*name)
                                    ),
                                ));
                            }
                        }
                    }
                    thir_pats.push(sub_pat);
                }
                let unified_ty = first_ty.unwrap_or(expected_ty);
                thir::Pattern {
                    kind: thir::PatternKind::Or(thir_pats),
                    ty: unified_ty,
                    span,
                }
            }
            Pat::Range {
                start,
                end,
                inclusive,
            } => {
                let start_opt = start.as_ref().map(crate::unify::thir_literal);
                let end_opt = end.as_ref().map(crate::unify::thir_literal);
                let ty = expected_ty;
                if !self.ctx.is_unresolved(ty) {
                    if let Some(lit) = start.as_ref() {
                        let lit_ty = crate::unify::literal_ty(self.ctx, self.infer, lit);
                        self.unify(lit_ty, ty, span);
                    }
                    if let Some(lit) = end.as_ref() {
                        let lit_ty = crate::unify::literal_ty(self.ctx, self.infer, lit);
                        self.unify(lit_ty, ty, span);
                    }
                }
                thir::Pattern {
                    kind: thir::PatternKind::Range {
                        start: start_opt,
                        end: end_opt,
                        inclusive: *inclusive,
                    },
                    ty,
                    span,
                }
            }
            Pat::Slice {
                prefix: hir_prefix,
                rest: hir_rest,
                suffix: hir_suffix,
            } => {
                // Determine element type of the expected array/slice,
                // peeling reference layers (`&[T]`, `&[T; N]`).
                let mut peeled = expected_ty;
                while let TyKind::Ref(_, inner, _) = self.ctx.ty_kind(peeled) {
                    peeled = *inner;
                }
                let elem_ty = match self.ctx.ty_kind(peeled) {
                    TyKind::Array(ety, _) | TyKind::Slice(ety) => *ety,
                    _ => {
                        // CT-2 M3.4: emit + carry the minted token.
                        let token = emit_error_diag(
                            self.diagnostics,
                            GlyimDiagnostic::type_error(
                                span,
                                "slice pattern requires array or slice type",
                            ),
                        );
                        self.error_ty_from(token)
                    }
                };
                if self.ctx.is_unresolved(elem_ty) {
                    return thir::Pattern::err(span);
                }
                // Elements before/after the `..` are element patterns; the
                // rest binds the middle as a slice of the element type.
                let prefix: Vec<thir::Pattern> = hir_prefix
                    .iter()
                    .map(|&sub_id| self.check_pattern(sub_id, elem_ty, span))
                    .collect();
                // The rest must be *sized*: for an array scrutinee it is
                // the remaining array (`[T; N-k]`, as Rust binds it), for a
                // slice scrutinee a reference to the middle (`&[T]`). A bare
                // `[T]` would be an unsized local.
                let named = hir_prefix.len() + hir_suffix.len();
                let rest_ty = match self.ctx.ty_kind(peeled) {
                    TyKind::Array(_, len_const) => {
                        let n = match &len_const.kind {
                            glyim_type::ConstKind::Uint(n) => *n,
                            glyim_type::ConstKind::Int(n) => *n as u128,
                            _ => 0,
                        };
                        let rem = n.saturating_sub(named as u128);
                        let len = glyim_type::Const {
                            kind: glyim_type::ConstKind::Uint(rem),
                            ty: self.ctx.mk_ty(TyKind::Uint(glyim_core::UintTy::Usize)),
                        };
                        self.ctx.mk_ty(TyKind::Array(elem_ty, len))
                    }
                    _ => {
                        let slice_ty = self.ctx.mk_ty(TyKind::Slice(elem_ty));
                        self.ctx.mk_ref(
                            glyim_type::Region::Erased,
                            slice_ty,
                            glyim_core::primitives::Mutability::Not,
                        )
                    }
                };
                let slice_pat: Option<Box<thir::Pattern>> =
                    hir_rest.map(|rest_id| Box::new(self.check_pattern(rest_id, rest_ty, span)));
                let suffix: Vec<thir::Pattern> = hir_suffix
                    .iter()
                    .map(|&sub_id| self.check_pattern(sub_id, elem_ty, span))
                    .collect();
                // Fixed-size array patterns must name at most `N` elements
                // (exactly `N` without a `..`); otherwise the pattern can
                // never match. (Plan §9.2: slice-pattern length must be
                // validated. Slices `[T]` are runtime-sized and cannot be
                // checked statically, so only `Array` subjects get the
                // arity check.)
                if let TyKind::Array(_, len_const) = self.ctx.ty_kind(peeled) {
                    let n = match &len_const.kind {
                        glyim_type::ConstKind::Uint(n) => *n as usize,
                        glyim_type::ConstKind::Int(n) => *n as usize,
                        _ => usize::MAX,
                    };
                    let named = prefix.len() + suffix.len();
                    let bad = if slice_pat.is_some() {
                        named > n
                    } else {
                        named != n
                    };
                    if bad {
                        self.diagnostics.push(GlyimDiagnostic::type_error(
                            span,
                            format!(
                                "slice pattern matches {named} element(s) but array has {n} element(s)"
                            ),
                        ));
                    }
                }
                thir::Pattern {
                    kind: thir::PatternKind::Slice {
                        prefix,
                        slice: slice_pat,
                        suffix,
                    },
                    ty: expected_ty,
                    span,
                }
            }
            _ => {
                self.diagnostics.push(GlyimDiagnostic::type_error(
                    span,
                    "unsupported pattern kind",
                ));
                thir::Pattern::err(span)
            }
        }
    }

    /// Resolve a pattern path (struct or enum-variant name) to the
    /// `LocalDefId` of the thing it names. Variants live in the value
    /// namespace; structs/enums live in the type namespace. Uses the def map's
    /// `Resolver` so multi‑segment paths (e.g. `OptionI32::Some`) walk the
    /// module tree correctly.
    fn resolve_pat_path_local(&self, path: &glyim_hir::Path) -> Option<LocalDefId> {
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
        let resolver = glyim_def_map::Resolver::new(
            &self.def_map.modules,
            self.def_map.root,
            self.current_module,
        );
        let resolved = resolver.resolve_path(&core_path);
        resolved
            .values
            .or(resolved.types)
            .map(|(local, _vis)| local)
    }
}
