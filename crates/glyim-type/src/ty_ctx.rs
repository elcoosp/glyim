use crate::adt_def::*;
use crate::auto_trait::*;
use crate::display::TypeLookup;
use crate::flags::TypeFlags;
use crate::fn_sig::FnSig;
use crate::lang_items::LangItems;
use crate::region::Region;
use crate::substitution::*;
use crate::ty::*;
use crate::ty_ctx_mut::TyCtxMut;
use crate::type_arena::TypeArena;
use glyim_core::arena::IndexVec;
use glyim_core::def_id::{
    AdtId, ClosureId, ConstDefId, FnDefId, LocalDefId, OpaqueTyId, StaticDefId, TraitDefId,
};
use glyim_core::interner::{Interner, Name};
use glyim_core::primitives::Mutability;
use rustc_hash::{FxHashMap, FxHashSet};

/// `TyCtx`.
pub struct TyCtx {
    /// Shared, canonical type table for this compilation (see `type_arena`).
    /// An `Arc` so handles allocated by any derived `TyCtxMut` are valid
    /// here — the fix for the cross-context handle-validity ("aliasing") class
    /// — while the arena is freed when the last view of the compilation drops.
    pub(crate) arena: std::sync::Arc<TypeArena>,
    pub(crate) regions: IndexVec<RegionVid, Region>,
    pub(crate) resolver: Interner,
    pub(crate) auto_trait_registry: AutoTraitRegistry,
    pub(crate) deref_registry: crate::deref::DerefRegistry,
    pub(crate) adt_reprs: FxHashMap<AdtId, AdtRepr>,
    /// Concrete hidden types for opaque types (`impl Trait` / `type X = impl
    /// Trait`). Populated at the opaque type's defining use (by typeck) so that
    /// auto-trait computation (§7.2) can recurse into the underlying type
    /// instead of assuming zero auto traits.
    pub(crate) opaque_hidden: FxHashMap<OpaqueTyId, Ty>,
    pub(crate) interior_mutable_adt_ids: FxHashSet<AdtId>,
    /// `Struct`.
    pub adt_defs: FxHashMap<AdtId, AdtDef>,
    /// Maps an ADT's (HIR-interned) name to its `AdtId`. Populated by
    /// `register_adt_with_name` during typeck so ADT type resolution by name
    /// works on the frozen context too.
    pub(crate) adt_by_name: FxHashMap<Name, AdtId>,
    pub(crate) trait_defs: FxHashMap<glyim_core::def_id::TraitDefId, crate::TraitDef>,
    /// Maps a trait's (interned) name to its `TraitDefId` (mirror of the
    /// `TyCtxMut::trait_by_name` table, carried into the frozen context so
    /// lowering/codegen passes holding only a `&TyCtx` can resolve builtin
    /// trait names). Populated by `freeze` from the `TyCtxMut` table.
    pub trait_by_name: FxHashMap<Name, glyim_core::def_id::TraitDefId>,
    pub(crate) variant_types: FxHashMap<AdtId, Vec<Ty>>,
    pub(crate) fn_sigs: FxHashMap<FnDefId, FnSig>,
    /// Reverse index from builtin method `FnDefId` to (`AdtId`, Name).
    pub(crate) builtin_fn_index: FxHashMap<FnDefId, (AdtId, Name)>,
    /// Inherent impl methods: `(AdtId, Name) -> FnDefId`. Populated from
    /// `TyCtxMut::inherent_method_fns` at freeze time.
    pub(crate) inherent_method_fns: FxHashMap<(AdtId, Name), FnDefId>,
    /// Name-keyed mirror of `inherent_method_fns`.
    pub(crate) inherent_methods_by_name: FxHashMap<(Name, Name), FnDefId>,
    /// name (e.g. `glyim_stdout_write`). Codegen uses this to declare and
    /// call the C symbol directly rather than emitting `__glyim_fn_{id}`.
    pub(crate) extern_fns: FxHashMap<FnDefId, String>,
    pub(crate) const_fns: FxHashMap<FnDefId, String>,
    pub(crate) const_tys: FxHashMap<ConstDefId, Ty>,
    /// Value types of `static` items, keyed by their def id. Populated
    /// by typeck when checking the static; consumed by `check_path` so
    /// that a bare static path resolves to `thir::ExprKind::StaticRef`
    /// with the right type.
    pub(crate) static_tys: FxHashMap<StaticDefId, Ty>,
    /// Mutability of each static item. Consumed by `StaticRef` lowering
    /// so codegen can emit a mutable global for `static mut`.
    pub(crate) static_is_mut: FxHashMap<StaticDefId, bool>,
    pub(crate) closure_sigs: FxHashMap<ClosureId, FnSig>,
    /// `ClosureId` → synthetic `AdtId` for the closure's captured environment
    /// (populated by `TyCtxMut::register_closure`). Lets the debug-info pass
    /// recover per-capture member types from a `TyKind::Closure`.
    pub(crate) closure_adt_map: FxHashMap<ClosureId, AdtId>,
    /// Concrete associated-type projection table (see `TyCtxMut::impl_assoc_types`).
    pub(crate) impl_assoc_types: FxHashMap<(Ty, glyim_core::def_id::TraitDefId), Vec<(Name, Ty)>>,
    pub(crate) body_tys: FxHashMap<LocalDefId, Ty>,
    pub(crate) lang_items: LangItems,
    /// `AdtId`s that have an explicit `Drop` impl (or are owning builtins such as
    /// `String`/`Vec`/`Box`). Consulted by `needs_drop` so that a type whose
    /// *fields* are all primitives (e.g. `String` backed by a raw pointer) is
    /// still correctly reported as needing drop glue. Populated via
    /// `TyCtxMut::mark_has_drop`.
    pub(crate) drop_impls: FxHashSet<AdtId>,
    /// Concrete trait-method dispatch table, populated during typeck from
    /// `impl Trait for Type` items: maps `(trait_def_id, Self-AdtId)` to the
    /// method name → `FnDefId` of that impl's method. Lets monomorphization
    /// and the MIR interpreter devirtualize a generic-bound call
    /// (`f.poll()` where `f: F: Future`) once the receiver's concrete type is
    /// known, without re-scanning the HIR.
    pub(crate) impl_method_fns:
        FxHashMap<(glyim_core::def_id::TraitDefId, Ty), FxHashMap<Name, FnDefId>>,
}

impl TyCtx {
    /// `to_mut`.
    /// Produce a fresh `TyCtxMut` that **shares the same canonical type arena**
    /// as this frozen context. Any type/substitution allocated through the
    /// returned mutator is valid when read back through this (or any other)
    /// view of the compilation — this is what makes drop-glue elaboration able
    /// to synthesize flag-array types without breaking the consumer's handles
    /// (the P0 canonical-interner fix). Unlike the old deep-`Vec`-clone
    /// `to_mut`, this copies only the `&'static` arena pointer, so it is cheap
    /// and cannot desynchronize the tables.
    #[must_use]
    pub fn to_mut(&self) -> TyCtxMut {
        TyCtxMut::from_ty_ctx(self)
    }

    /// `ty_kind`.
    #[must_use]
    pub fn ty_kind(&self, ty: Ty) -> &TyKind {
        self.arena.ty_kind(ty)
    }

    /// Bounds-checked `ty_kind` (see `TypeArena::try_ty_kind`).
    #[must_use]
    pub fn try_ty_kind(&self, ty: Ty) -> Option<&TyKind> {
        self.arena.try_ty_kind(ty)
    }

    /// The shared, canonical [`TypeArena`] every view of this compilation
    /// resolves handles through.
    ///
    /// Exposing the arena is the consumer face of the shared-interner
    /// design (see `type_arena`): the returned `Arc` clones are cheap, and
    /// the arena's allocation face is `&self`, so concurrent views may
    /// intern and read through the same table (plan §6 M3.4: the soundness
    /// model must not rest on a single-threaded-per-compilation convention).
    #[must_use]
    pub fn shared_arena(&self) -> &std::sync::Arc<TypeArena> {
        &self.arena
    }

    /// Access the language-item registry (builtin `Option`/`Range`/`Drop`/…).
    #[must_use]
    pub fn lang_items(&self) -> &LangItems {
        &self.lang_items
    }

    /// `ty_flags`.
    #[must_use]
    pub fn ty_flags(&self, ty: Ty) -> TypeFlags {
        self.arena.ty_flags(ty)
    }

    /// `substitution_args`.
    #[must_use]
    pub fn substitution_args(&self, sub: Substitution) -> &[GenericArg] {
        self.arena.substitution_args(sub)
    }

    /// Intern a type into the shared (per-compilation) arena. Safe on a frozen
    /// `&TyCtx` because the arena is `&'static` and interning is the only
    /// mutation — under the single-threaded-per-compilation invariant this is
    /// sound (same design as the P0 canonical interner). Needed by lowering
    /// passes that synthesize types while only holding a `&TyCtx`
    /// (e.g. `PipelineLowerCtx::iterator_next_fn`, Phase 1 `GLYIM_DESTUB_PLAN`).
    #[must_use]
    pub fn mk_ty(&self, kind: TyKind) -> Ty {
        let flags = crate::flags::compute_flags(&kind, self, 0);
        self.arena.alloc_ty(kind, flags)
    }

    /// Build a reference type, interning into the shared arena (see `mk_ty`).
    #[must_use]
    pub fn mk_ref(&self, region: Region, ty: Ty, mutability: Mutability) -> Ty {
        self.mk_ty(TyKind::Ref(region, ty, mutability))
    }

    /// Intern a substitution into the shared arena (see `mk_ty`).
    #[must_use]
    pub fn intern_substitution(&self, args: Vec<GenericArg>) -> Substitution {
        self.arena.intern_substitution(args)
    }

    /// Resolve a registered ADT by its (HIR-interned) name. Populated by
    /// `register_adt_with_name` during typeck and carried into the frozen
    /// context, so lowering passes holding only a `&TyCtx` can map a type name
    #[must_use]
    pub fn adt_id_by_name(&self, name: Name) -> Option<AdtId> {
        self.adt_by_name.get(&name).copied()
    }

    /// Recursive substitution — see `TypeLookup::subst_ty`.
    #[must_use]
    pub fn subst_ty_recursive(&self, ty: Ty, subst: Substitution) -> Ty {
        match self.ty_kind(ty) {
            TyKind::Param(p) => self
                .substitution_args(subst)
                .get(p.index as usize)
                .and_then(|a| match a {
                    GenericArg::Ty(t) => Some(*t),
                    _ => None,
                })
                .unwrap_or(ty),
            TyKind::Adt(id, sub) => {
                let new_sub = self.subst_substitution_recursive(*sub, subst);
                self.mk_ty(TyKind::Adt(*id, new_sub))
            }
            TyKind::Tuple(sub) => {
                let new_sub = self.subst_substitution_recursive(*sub, subst);
                self.mk_ty(TyKind::Tuple(new_sub))
            }
            TyKind::Ref(region, inner, mutability) => {
                let inner_subst = self.subst_ty_recursive(*inner, subst);
                self.mk_ty(TyKind::Ref(region.clone(), inner_subst, *mutability))
            }
            TyKind::RawPtr(inner, mutability) => {
                let inner_subst = self.subst_ty_recursive(*inner, subst);
                self.mk_ty(TyKind::RawPtr(inner_subst, *mutability))
            }
            TyKind::Slice(inner) => {
                let inner_subst = self.subst_ty_recursive(*inner, subst);
                self.mk_ty(TyKind::Slice(inner_subst))
            }
            TyKind::Array(inner, len) => {
                let inner_subst = self.subst_ty_recursive(*inner, subst);
                self.mk_ty(TyKind::Array(inner_subst, len.clone()))
            }
            _ => ty,
        }
    }

    fn subst_substitution_recursive(&self, sub: Substitution, outer: Substitution) -> Substitution {
        let args: Vec<GenericArg> = self
            .substitution_args(sub)
            .iter()
            .map(|a| match a {
                GenericArg::Ty(t) => GenericArg::Ty(self.subst_ty_recursive(*t, outer)),
                other => other.clone(),
            })
            .collect();
        self.intern_substitution(args)
    }

    /// Substitute the *impl's* generic params into its stored associated type,
    /// using the query self type's concrete args at the positions where the
    /// impl's self type had a `Param`.
    ///
    /// See HANDOFF s16 §3 (Bug 2). An impl
    /// `impl<T> Iterator for VecIntoIter<T> { type Item = T; }` stores
    /// `VecIntoIter<Param(0, T)>.Item = Param(0, T)`. A query for
    /// `VecIntoIter<i32>::Item` reaches the assoc lookup with
    /// `impl_self_ty = VecIntoIter<Param(0, T)>`,
    /// `query_self_ty = VecIntoIter<i32>`, `assoc = Param(0, T)`; this
    /// helper substitutes `{0 -> i32}` and returns `i32`.
    fn subst_impl_params_into_assoc(&self, impl_self_ty: Ty, query_self_ty: Ty, assoc: Ty) -> Ty {
        let (impl_sub, query_sub) = match (self.ty_kind(impl_self_ty), self.ty_kind(query_self_ty))
        {
            (TyKind::Adt(_, a), TyKind::Adt(_, b)) => (*a, *b),
            _ => return assoc,
        };
        let impl_args = self.substitution_args(impl_sub);
        let query_args = self.substitution_args(query_sub);
        let mut slots: Vec<Option<Ty>> = vec![None; impl_args.len().max(query_args.len())];
        let mut any_filled = false;
        for (ia, qa) in impl_args.iter().zip(query_args.iter()) {
            if let (GenericArg::Ty(it), GenericArg::Ty(qt)) = (ia, qa) {
                if let TyKind::Param(p) = self.ty_kind(*it) {
                    let idx = p.index as usize;
                    if slots.len() <= idx {
                        slots.resize(idx + 1, None);
                    }
                    slots[idx] = Some(*qt);
                    any_filled = true;
                }
            }
        }
        if !any_filled {
            return assoc;
        }
        let unit = self.mk_ty(TyKind::Unit);
        let args: Vec<GenericArg> = slots
            .into_iter()
            .map(|s| GenericArg::Ty(s.unwrap_or(unit)))
            .collect();
        let subst = self.intern_substitution(args);
        self.subst_ty_recursive(assoc, subst)
    }

    /// region.
    #[must_use]
    pub fn region(&self, vid: RegionVid) -> &Region {
        &self.regions[vid]
    }

    /// resolver.
    #[must_use]
    pub fn resolver(&self) -> &Interner {
        &self.resolver
    }

    /// `name_str`.
    #[must_use]
    pub fn name_str(&self, name: Name) -> &str {
        self.resolver.resolve(name)
    }

    /// Resolve an associated-type projection `Self::Item` / `Type::Item` to its
    /// defining type via the projection table populated at impl-registration
    /// time (plan unstub-5 P5). Returns `None` when no matching impl exists.
    #[must_use]
    pub fn resolve_associated_type(
        &self,
        self_ty: Ty,
        trait_def_id: TraitDefId,
        assoc_name: Name,
    ) -> Option<Ty> {
        // Fast path: exact (self_ty handle, trait) match. `Ty` equality is by
        // interned raw index, so two handles for the same logical type (e.g.
        // the same `Adt` reached via different code paths) may have different
        // raw indices and miss here.
        let exact = self
            .impl_assoc_types
            .get(&(self_ty, trait_def_id))
            .and_then(|entries| {
                entries
                    .iter()
                    .find(|(name, _)| *name == assoc_name)
                    .map(|(_, ty)| *ty)
            });
        if exact.is_some() {
            return exact;
        }
        // Fallback: match by the underlying `AdtId` (the by_self_ty semantics).
        // An impl's associated type is keyed by the self type's ADT, not a
        // specific `Ty` handle, so this resolves projections whose `self`
        // carries a different raw index than the one used at impl registration
        // (e.g. generic `F::Output` after the call's `substs` substitution at
        // codegen — the M5 single-await `block_on` resolution gap).
        let by_adt = match self.ty_kind(self_ty) {
            TyKind::Adt(adt_id, _) => {
                let self_adt = *adt_id;
                self.impl_assoc_types
                    .iter()
                    .find(|((sty, trait_id), entries)| {
                        *trait_id == trait_def_id
                            && matches!(self.ty_kind(*sty), TyKind::Adt(b, _) if b == &self_adt)
                            && entries.iter().any(|(n, _)| *n == assoc_name)
                    })
                    .and_then(|((impl_sty, _), entries)| {
                        entries
                            .iter()
                            .find(|(name, _)| *name == assoc_name)
                            .map(|(_, ty)| {
                                self.subst_impl_params_into_assoc(*impl_sty, self_ty, *ty)
                            })
                    })
            }
            _ => None,
        };
        if by_adt.is_some() {
            return by_adt;
        }
        // Final fallback: the projection's `self_ty` may still be an unresolved
        // `Param` at codegen (the call-site substitution did not inline the
        // concrete `Self` into the projection's inner `trait_ref.substs`). When
        // no self-directed entry matches, resolve by `(trait_def_id, assoc_name)`
        // alone — correct for the common single-impl case (e.g. `Future::Output`)
        // and only reached when both self-directed lookups missed. If multiple
        // distinct impls could satisfy the trait+name, we conservatively refuse
        // (return `None`) rather than guess.
        let mut found: Option<Ty> = None;
        let mut ambiguous = false;
        for ((_, tid), entries) in &self.impl_assoc_types {
            if *tid != trait_def_id {
                continue;
            }
            for (n, ty) in entries {
                if *n == assoc_name && found != Some(*ty) {
                    if found.is_some() {
                        ambiguous = true;
                        break;
                    }
                    found = Some(*ty);
                }
            }
            if ambiguous {
                break;
            }
        }
        if ambiguous { None } else { found }
    }

    /// Resolve an associated-type projection `Self::Item` / `Type::Item` to its
    /// defining type via the projection table populated at impl-registration
    /// time (plan unstub-5 P5). Returns `None` when no matching impl exists.
    /// Unlike `resolve_associated_type`, this reverse lookup finds the entry by
    /// `self_ty` + assoc name alone (the bug-aware variant used when the trait
    /// is not yet known at the call site) — used for concrete `Type::Item` paths.
    /// Like [`Self::resolve_associated_type_by_self_ty`] but keys on the
    /// associated-type *name string* rather than a `Name` handle. This is
    /// robust against cross-arena `Name` handle mismatches (the codegen
    /// `TyCtx` and the typeck `TyCtxMut` may intern the same identifier into
    /// different `Name` indices), which would otherwise make a handle-based
    /// lookup miss a perfectly valid impl.
    #[must_use]
    pub fn resolve_associated_type_by_self_ty_name(
        &self,
        self_ty: Ty,
        assoc_name: &str,
    ) -> Option<Ty> {
        let self_adt = match self.ty_kind(self_ty) {
            TyKind::Adt(adt_id, _) => Some(*adt_id),
            _ => None,
        };
        self.impl_assoc_types
            .iter()
            .find(|((sty, _), entries)| {
                let sty_matches = match self_adt {
                    Some(a) => matches!(self.ty_kind(*sty), TyKind::Adt(b, _) if b == &a),
                    None => *sty == self_ty,
                };
                sty_matches && entries.iter().any(|(n, _)| self.name_str(*n) == assoc_name)
            })
            .and_then(|((impl_sty, _), entries)| {
                entries
                    .iter()
                    .find(|(name, _)| self.name_str(*name) == assoc_name)
                    .map(|(_, ty)| self.subst_impl_params_into_assoc(*impl_sty, self_ty, *ty))
            })
    }

    #[must_use]
    /// Resolve Associated Type By Self Ty.
    pub fn resolve_associated_type_by_self_ty(&self, self_ty: Ty, assoc_name: Name) -> Option<Ty> {
        let self_adt = match self.ty_kind(self_ty) {
            TyKind::Adt(adt_id, _) => Some(*adt_id),
            _ => None,
        };
        self.impl_assoc_types
            .iter()
            .find(|((sty, _), entries)| {
                let sty_matches = match self_adt {
                    Some(a) => matches!(self.ty_kind(*sty), TyKind::Adt(b, _) if b == &a),
                    None => *sty == self_ty,
                };
                sty_matches && entries.iter().any(|(n, _)| *n == assoc_name)
            })
            .and_then(|((impl_sty, _), entries)| {
                entries
                    .iter()
                    .find(|(name, _)| *name == assoc_name)
                    .map(|(_, ty)| self.subst_impl_params_into_assoc(*impl_sty, self_ty, *ty))
            })
    }

    /// `is_copy`. Delegates to the shared `TypeLookup` definition so
    /// the frozen and mutable contexts cannot diverge.
    #[must_use]
    pub fn is_copy(&self, ty: Ty) -> bool {
        <Self as TypeLookup>::is_copy(self, ty)
    }

    /// Whether `ty` is `Sized` (has a known, non-zero/complete layout).
    ///
    /// Everything is sized except the genuinely unsized kinds: `str`, slice `[T]`,
    /// `dyn Trait` (trait objects), and ADTs whose last field is itself unsized
    /// (recursively). This is the structural `Sized` check used by the trait
    /// solver for `T: Sized` bounds (de-stubbing plan §8.1).
    #[must_use]
    pub fn is_sized(&self, ty: Ty) -> bool {
        match self.ty_kind(ty) {
            TyKind::Slice(_) | TyKind::Dynamic(..) | TyKind::Opaque(..) => false,
            TyKind::Array(inner, _) => self.is_sized(*inner),
            TyKind::Tuple(substs) => self.substitution_args(*substs).iter().all(|arg| match arg {
                GenericArg::Ty(t) => self.is_sized(*t),
                _ => true,
            }),
            TyKind::Adt(adt_id, _) => {
                if let Some(adt_def) = self.adt_def(*adt_id) {
                    // An ADT is sized unless it has a field that is unsized
                    // (the lang-level rule for the by-value-last-field DST).
                    adt_def
                        .variants
                        .iter()
                        .all(|v| v.fields.iter().all(|f| self.is_sized(f.ty)))
                } else {
                    // Unknown/unregistered ADT: conservatively treat as
                    // *un*sized so generic `T: Sized` bounds and codegen do not
                    // silently accept a type whose layout we cannot know.
                    // Surface in debug builds so a genuinely sized-but-unregistered
                    // ADT is not silently mishandled.
                    debug_assert!(
                        false,
                        "is_sized: unknown/unregistered ADT {adt_id:?}; assuming UNSIZED"
                    );
                    false
                }
            }
            _ => true,
        }
    }

    /// `unknown_ty`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: the tokenless fill kind (formerly the
    /// tokenless `error_ty()`). Not a failure fact — see `TyKind::Unknown`.
    #[must_use]
    pub fn unknown_ty(&self) -> Ty {
        Ty::UNKNOWN
    }

    /// `is_error`.
    ///
    /// Exact-kind face: true only when `ty` *is* a token-carrying
    /// `TyKind::Error`. Contrast [`TyCtx::ty_is_error`], the
    /// flag-based face that also fires for types containing an error
    /// component.
    #[must_use]
    pub fn is_error(&self, ty: Ty) -> bool {
        matches!(self.ty_kind(ty), TyKind::Error(_))
    }

    /// `is_unresolved`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: "no usable type here" — true for both
    /// successor kinds of the old `Ty::UNKNOWN` sentinel: the
    /// token-carrying `TyKind::Error` and the tokenless `TyKind::Unknown`
    /// fill. Guard comparisons (`ty != Ty::UNKNOWN` formerly) migrate to
    /// this face so both meanings stay out of downstream decisions.
    #[must_use]
    pub fn is_unresolved(&self, ty: Ty) -> bool {
        matches!(self.ty_kind(ty), TyKind::Error(_) | TyKind::Unknown)
    }

    /// `error_guar`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: extract the carried
    /// [`glyim_diag::ErrorGuaranteed`] from an error type so
    /// propagation sites re-carry the original failure proof instead of
    /// fabricating a fresh error type. `None` for every non-error kind.
    #[must_use]
    pub fn error_guar(&self, ty: Ty) -> Option<glyim_diag::ErrorGuaranteed> {
        match self.ty_kind(ty) {
            TyKind::Error(guar) => Some(*guar),
            _ => None,
        }
    }

    /// `never_ty`.
    #[must_use]
    pub fn never_ty(&self) -> Ty {
        Ty::NEVER
    }

    /// `unit_ty`.
    #[must_use]
    pub fn unit_ty(&self) -> Ty {
        Ty::UNIT
    }

    /// `bool_ty`.
    #[must_use]
    pub fn bool_ty(&self) -> Ty {
        Ty::BOOL
    }

    /// `ty_is_error`.
    #[must_use]
    pub fn ty_is_error(&self, ty: Ty) -> bool {
        self.ty_flags(ty).contains(TypeFlags::HAS_ERROR)
    }

    /// `ty_has_depth_overflow`.
    #[must_use]
    pub fn ty_has_depth_overflow(&self, ty: Ty) -> bool {
        self.ty_flags(ty).contains(TypeFlags::HAS_DEPTH_OVERFLOW)
    }

    /// `auto_trait_flags`.
    #[must_use]
    pub fn auto_trait_flags(&self, ty: Ty) -> AutoTraitFlags {
        compute_auto_traits(ty, self, &self.auto_trait_registry, &self.adt_reprs)
    }

    /// `implements_auto_trait`.
    #[must_use]
    pub fn implements_auto_trait(&self, ty: Ty, auto_trait: AutoTrait) -> bool {
        self.auto_trait_flags(ty).contains(auto_trait.flag())
    }

    /// `has_negative_impl`.
    #[must_use]
    pub fn has_negative_impl(&self, adt_id: AdtId, auto_trait: AutoTrait) -> bool {
        self.auto_trait_registry
            .has_negative_impl(adt_id, auto_trait)
    }

    /// Mechanically dereference a type for auto-deref in method resolution
    /// (de-stubbing plan §9.1). Handles the structural cases that need no trait
    /// database: shared/mutable references and raw pointers. ADT `Deref` impls
    /// (e.g. `Box<T>`, `Rc<T>`) require the `Deref` trait impl to be registered,
    /// which is gated on the HIR → `TraitContext` population, so they return
    /// `None` here rather than guessing.
    #[must_use]
    pub fn deref_ty(&self, ty: Ty) -> Option<Ty> {
        match self.ty_kind(ty) {
            TyKind::Ref(_, inner, _) => Some(*inner),
            TyKind::RawPtr(inner, _) => Some(*inner),
            // Phase 5 (GLYIM_DESTUB_PLAN): also consult the Deref impl registry
            // so autoderef can step through user `impl Deref` for ADTs
            // (Box/Rc/Vec/etc.), not just the structural &T / *T cases.
            TyKind::Adt(adt_id, sub) => {
                if let Some(target) = self.deref_registry.exact_target(ty) {
                    return Some(target);
                }
                // Generic `impl<T> Deref for Adt<T> { type Target = T; }`: the
                // target is one of the self parameters, substituted
                // positionally.
                if let Some((_self_params, target)) = self.deref_registry.template(*adt_id) {
                    if let TyKind::Param(p) = self.ty_kind(*target)
                        && let Some(arg) = self.substitution_args(*sub).get(p.index as usize)
                        && let GenericArg::Ty(t) = arg
                    {
                        return Some(*t);
                    }
                    // `impl<T> Deref for Vec<T> { type Target = [T]; }`: the
                    // registered target is a structural `Slice(Param(i))`.
                    // `TyCtx::mk_ty` interns into the shared arena and takes
                    // `&self` (safe on a frozen context under the
                    // single-threaded-per-compilation invariant), so the
                    // concrete `[T]` can be materialised here. Without this,
                    // autoderef on a `Vec<T>` stopped at the ADT and never
                    // reached `[T]`, so `impl Iterator for &[T]` was invisible
                    // to `for x in &v`.
                    if let TyKind::Slice(inner) = self.ty_kind(*target)
                        && let TyKind::Param(p) = self.ty_kind(*inner)
                        && let Some(GenericArg::Ty(t)) =
                            self.substitution_args(*sub).get(p.index as usize)
                    {
                        return Some(self.mk_ty(TyKind::Slice(*t)));
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// registered `Deref::Target` type for a `Deref`-implementing ADT, as
    /// recorded by `populate_deref_registry` during typeck. Returns `None` if
    /// no `impl Deref` for `adt_id` was registered.
    #[must_use]
    pub fn deref_registry_target_for(&self, adt_id: AdtId) -> Option<Ty> {
        self.deref_registry
            .template(adt_id)
            .map(|(_self_params, target)| *target)
    }

    /// `has_manual_impl`.
    #[must_use]
    pub fn has_manual_impl(&self, adt_id: AdtId, auto_trait: AutoTrait) -> bool {
        self.auto_trait_registry.has_manual_impl(adt_id, auto_trait)
    }

    /// `adt_repr`.
    #[must_use]
    pub fn adt_repr(&self, adt_id: AdtId) -> Option<&AdtRepr> {
        self.adt_reprs.get(&adt_id)
    }

    /// `field_ty`.
    #[must_use]
    pub fn field_ty(&self, adt_id: AdtId, field_idx: usize) -> Ty {
        if let Some(def) = self.adt_defs.get(&adt_id) {
            return def
                .fields
                .as_slice()
                .get(field_idx)
                .map_or_else(|| self.unknown_ty(), |f| f.ty);
        }
        if let Some(repr) = self.adt_reprs.get(&adt_id) {
            return repr
                .field_tys
                .get(field_idx)
                .copied()
                .unwrap_or_else(|| self.unknown_ty());
        }
        self.unknown_ty()
    }

    /// `adt_def`.
    /// Snapshot of every registered ADT id. Used by post-inference passes
    /// (`glyim_typeck::zonk`) that fold inference variables out of
    /// `AdtDef` field types.
    /// T093-PATCHED [TCK-27]: reverse lookup — return the interned name
    /// for an `AdtId`. The forward `adt_by_name` map is `Name -> AdtId`;
    /// this scans it to answer `AdtId -> Name`. Needed by the typeck
    /// builtin-method fallback so `my_struct.unwrap()` can be rejected
    /// (the ADT's name is not Option/Result).
    #[must_use]
    pub fn adt_name_for_id(&self, id: AdtId) -> Option<Name> {
        self.adt_by_name
            .iter()
            .find_map(|(name, aid)| if *aid == id { Some(*name) } else { None })
    }

    #[must_use]
    /// Adt Def Ids.
    pub fn adt_def_ids(&self) -> Vec<AdtId> {
        self.adt_defs.keys().copied().collect()
    }

    #[must_use]
    /// Adt Def.
    pub fn adt_def(&self, id: AdtId) -> Option<&AdtDef> {
        self.adt_defs.get(&id)
    }

    /// Number of generic type parameters declared on `adt_id`
    /// (`struct S<T, U>` → 2). Returns 0 for non-generic ADTs and for unknown
    /// ADT ids. Drives substitution-arity checking in type resolution
    /// (unstub-5 P1.4).
    #[must_use]
    pub fn adt_generic_arity(&self, adt_id: AdtId) -> usize {
        self.adt_defs
            .get(&adt_id)
            .map_or(0, |d| d.generic_params.len())
    }

    /// Resolve a trait method call on a *concrete* receiver type to the
    /// implementing function's `FnDefId`. Used to devirtualize generic-bound
    /// calls (`f.poll()` where `f: F: Future` becomes a call on the
    /// monomorphized `TwoFuture`) at monomorphization and interpretation time,
    /// without re-scanning the HIR.
    ///
    /// `recv_ty` is the (already-concrete) type of the call's first argument
    /// (the receiver). The receiver may be `Self`, `&Self`, or `&mut Self`, so
    /// all three shapes are probed. Returns `None` if no `impl` of
    /// `trait_def_id` for the receiver's underlying ADT defines `method_name`.
    #[must_use]
    pub fn resolve_trait_method(
        &self,
        trait_def_id: glyim_core::def_id::TraitDefId,
        recv_ty: Ty,
        method_name: Name,
    ) -> Option<FnDefId> {
        // Peel any leading reference(s) so the impl lookup sees the underlying
        // `Self` type. A method call `f.poll()` carries a `&mut Self` receiver,
        // but the `impl Future for TwoFuture` is keyed on `TwoFuture` itself —
        // and `impl FromStr for i32` on the primitive `i32`.
        let mut base = recv_ty;
        while let TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        // The table is keyed on the exact `Self` type. Look it up directly
        // (this now covers primitives, which have no `AdtId`), then fall back
        // to the shared/mut reference forms for impls written on `&T`/`&mut T`.
        let candidates = [
            base,
            self.mk_ref(Region::Erased, base, Mutability::Not),
            self.mk_ref(Region::Erased, base, Mutability::Mut),
        ];
        for cand in candidates {
            if let Some(methods) = self.impl_method_fns.get(&(trait_def_id, cand))
                && let Some(&fn_def_id) = methods.get(&method_name)
            {
                return Some(fn_def_id);
            }
        }
        None
    }

    /// Resolve a type's `Drop::drop` without knowing the `Drop` trait's
    /// `TraitDefId`.
    ///
    /// `Drop` is declared in the stdlib (`core/ops.g`) *and* registered as a
    /// synthetic builtin (2002); which id an `impl Drop for X` is recorded
    /// under depends on how its trait path resolved during type-checking. In
    /// practice it is the def-map id. Callers that need "which function is
    /// this type's destructor" therefore cannot hardcode 2002 — scan the
    /// dispatch table for a `drop` entry keyed on `ty` under any trait id.
    #[must_use]
    pub fn drop_method_for(&self, ty: Ty) -> Option<FnDefId> {
        let drop_name = self.resolver().intern("drop");
        let mut base = ty;
        while let TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        let mut found: Option<FnDefId> = None;
        for ((_, self_ty), methods) in &self.impl_method_fns {
            if self.template_self_matches(*self_ty, base)
                && let Some(&fn_id) = methods.get(&drop_name)
            {
                found = Some(fn_id);
            }
        }
        found
    }

    /// The generic-argument substitution a `Drop::drop` method is
    /// monomorphized with for `ty`.
    ///
    /// `impl<T> Drop for MutexGuard<'_, T>` registers its method under the
    /// template `MutexGuard<'_, Param(0)>`, so the concrete ADT arguments
    /// (`['_, i32]`) are exactly the impl's generic arguments — the same
    /// alignment typeck uses for method calls on an ADT receiver.
    #[must_use]
    pub fn drop_method_substs(&self, ty: Ty) -> Substitution {
        let mut base = ty;
        while let TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        match self.ty_kind(base) {
            TyKind::Adt(_, substs) if !substs.is_empty() => *substs,
            _ => Substitution::empty(),
        }
    }

    /// Resolve the `deref` method of the overloaded `Deref` impl that
    /// applies to `ty`.
    ///
    /// The dispatch table is keyed by the impl's *template* self type
    /// (`Rc<Param(0)>`), not the concrete instantiation (`Rc<i32>`), so the
    /// lookup matches structurally, treating a `Param` in the template as
    /// matching any argument type. The `Deref` trait id is not pinned (it is
    /// declared in the stdlib and may resolve to either the def-map or the
    /// synthetic id), so the scan keys on the method name instead.
    #[must_use]
    pub fn deref_method_for(&self, ty: Ty) -> Option<FnDefId> {
        self.impl_method_by_name_for_self_ty(ty, "deref")
    }

    /// Resolve the `deref_mut` method of the overloaded `DerefMut` impl that
    /// applies to `ty`. Mirrors [`Self::deref_method_for`]; writes through
    /// `*base` must go through this method so they land in the pointee rather
    /// than a temporary copy.
    #[must_use]
    pub fn deref_mut_method_for(&self, ty: Ty) -> Option<FnDefId> {
        self.impl_method_by_name_for_self_ty(ty, "deref_mut")
    }

    /// Scan the impl dispatch table for any trait providing `method` for `ty`,
    /// matching the impl's template self type structurally. Shared by the
    /// overloaded `Deref`/`DerefMut` method lookups.
    fn impl_method_by_name_for_self_ty(&self, ty: Ty, method: &str) -> Option<FnDefId> {
        let method_name = self.resolver().intern(method);
        let mut base = ty;
        while let TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        let mut found: Option<FnDefId> = None;
        for ((_, self_ty), methods) in &self.impl_method_fns {
            if let Some(&fn_id) = methods.get(&method_name)
                && self.template_self_matches(*self_ty, base)
            {
                found = Some(fn_id);
            }
        }
        found
    }

    /// Whether an impl's template self type unifies structurally with a
    /// concrete receiver type (a `Param` in the template matches any
    /// argument). Used by [`Self::deref_method_for`].
    fn template_self_matches(&self, template: Ty, concrete: Ty) -> bool {
        if template == concrete {
            return true;
        }
        match (self.ty_kind(template), self.ty_kind(concrete)) {
            (TyKind::Adt(a, sa), TyKind::Adt(b, sb)) if a == b => {
                let ta = self.substitution_args(*sa);
                let tb = self.substitution_args(*sb);
                ta.len() == tb.len()
                    && ta.iter().zip(tb.iter()).all(|(x, y)| match (x, y) {
                        (GenericArg::Ty(x), GenericArg::Ty(y)) => {
                            matches!(self.ty_kind(*x), TyKind::Param(_))
                                || self.template_self_matches(*x, *y)
                        }
                        _ => true,
                    })
            }
            (TyKind::Ref(_, ai, _), TyKind::Ref(_, bi, _)) => self.template_self_matches(*ai, *bi),
            (TyKind::Slice(a), TyKind::Slice(b)) => self.template_self_matches(*a, *b),
            (TyKind::Param(_), _) => true,
            _ => false,
        }
    }

    /// Resolve `Ty::method` (an associated function written on a type,
    /// e.g. `i32::default()`) without knowing the trait: scan the impl
    /// dispatch table for any trait implemented for `ty` that provides
    /// `method_name`. Peels reference layers like
    /// [`Self::resolve_trait_method`]. When several traits provide the
    /// name the first registered wins (the table is insertion-ordered by
    /// impl registration).
    #[must_use]
    pub fn trait_method_by_self_ty(&self, ty: Ty, method_name: Name) -> Option<FnDefId> {
        let mut base = ty;
        while let TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        for cand in [
            base,
            self.mk_ref(Region::Erased, base, Mutability::Not),
            self.mk_ref(Region::Erased, base, Mutability::Mut),
        ] {
            for ((_, self_ty), methods) in &self.impl_method_fns {
                if *self_ty == cand
                    && let Some(&fn_def_id) = methods.get(&method_name)
                {
                    return Some(fn_def_id);
                }
            }
        }
        None
    }

    /// Whether `adt_id` has an explicit `Drop` impl (or is a registered owning
    /// builtin). This is the single authority consulted by `needs_drop`; it
    /// replaces the previous per-crate guesses (`glyim-lower` hardcoded
    /// `String → true`, `glyim-opt` conservative `true` for unknown ADTs) which
    /// could disagree on identical types — the soundness risk flagged by the
    /// de-stubbing plan §8.2/§12.3.
    #[must_use]
    pub fn has_drop_impl(&self, adt_id: AdtId) -> bool {
        self.drop_impls.contains(&adt_id)
    }

    /// Authoritative `needs_drop` for the whole compiler.
    ///
    /// A type needs drop glue if it is `Copy`-adjacent (never needs drop), is a
    /// reference/raw-pointer (pointee is not owned), is a function pointer or
    /// function definition, or otherwise contains — transitively — a field that
    /// needs drop. Unions need drop (the user is responsible for the active
    /// variant). An `Adt` with a registered `Drop` impl needs drop regardless of
    /// its field types. Recursion is guarded by `visited` so self-referential
    /// types (e.g. `Box<Self>`) terminate; a cycle is treated as "needs drop" if
    /// any reachable field does, which is the correct answer for `Box<Self>`
    /// (the `Box` itself carries a `Drop` impl).
    ///
    /// Types the model cannot inspect (`dyn Trait`, projections,
    /// error/opaque types) return `false`: dropping them is impossible
    /// to do correctly without their concrete layout, and the
    /// alternative (spurious drop glue) is the worse failure mode.
    /// Generic parameters are the exception (GAP-0005): they return
    /// `true`, because drop-glue placement is decided on the generic
    /// MIR at lowering time and a `false` there silently skipped the
    /// destructor for every `T` local after monomorphization. The
    /// drop-flag scaffolding this emits is entry-initialized to
    /// `false` by glyim-lower (`ensure_entry_flag_inits`) so flags
    /// read on paths that skip their declaration arm are defined.
    #[must_use]
    pub fn needs_drop(&self, ty: Ty) -> bool {
        let mut visited = FxHashSet::default();
        self.needs_drop_rec(ty, &mut visited)
    }

    fn needs_drop_rec(&self, ty: Ty, visited: &mut FxHashSet<Ty>) -> bool {
        if self.is_copy(ty) {
            return false;
        }
        if !visited.insert(ty) {
            // Already exploring this type along the current path: a cycle.
            // Conservative `false` here; an enclosing field check may still
            // return `true` via an outer `Drop` impl or a non-cyclic field.
            return false;
        }
        let result = match self.ty_kind(ty) {
            TyKind::Ref(_, _, _) | TyKind::RawPtr(_, _) => false,
            // `String` is an owning builtin: it carries a destructor even though
            // it is represented as a standalone `TyKind` (no embedded `AdtId`),
            // so it must needs-drop. Mirrors the plan §8.2 intent of keying
            // drop-carrying-ness off the `Drop` lang item for owning types.
            TyKind::String => true,
            TyKind::FnPtr(_) | TyKind::FnDef(_, _) => false,
            TyKind::Param(_) => true,
            TyKind::Slice(inner) | TyKind::Array(inner, _) => self.needs_drop_rec(*inner, visited),
            TyKind::Tuple(substs) => self
                .substitution_args(*substs)
                .iter()
                .any(|a| matches!(a, GenericArg::Ty(t) if self.needs_drop_rec(*t, visited))),
            TyKind::Closure(_, substs) => self
                .substitution_args(*substs)
                .iter()
                .any(|a| matches!(a, GenericArg::Ty(t) if self.needs_drop_rec(*t, visited))),
            TyKind::Adt(adt_id, _substs) => {
                if self.has_drop_impl(*adt_id) {
                    return true;
                }
                match self.adt_def(*adt_id) {
                    Some(adt) => {
                        if adt.kind == AdtKind::Union {
                            return true;
                        }
                        adt.variants
                            .iter()
                            .any(|v| v.fields.iter().any(|f| self.needs_drop_rec(f.ty, visited)))
                    }
                    // Unregistered ADT: cannot inspect fields. Err toward no drop
                    // (see doc comment) rather than a spurious destructor.
                    None => false,
                }
            }
            _ => false,
        };
        visited.remove(&ty);
        result
    }

    /// `field_index`.
    #[must_use]
    pub fn field_index(&self, adt_id: AdtId, field_name: Name) -> Option<usize> {
        if let Some(def) = self.adt_defs.get(&adt_id) {
            for (i, field) in def.fields.iter_enumerated() {
                if field.name == field_name {
                    return Some(i.index());
                }
            }
        }
        None
    }

    /// `fn_sig`.
    #[must_use]
    pub fn fn_sig(&self, def_id: FnDefId) -> Option<&FnSig> {
        self.fn_sigs.get(&def_id)
    }

    /// Every synthetic `FnDefId` in the builtin-method registry.
    ///
    /// Used by registry-consistency tests: every id here must also have an
    /// entry in `fn_sigs` (codegen resolves the call ABI through `fn_sig`).
    #[must_use]
    pub fn builtin_fn_ids(&self) -> Vec<FnDefId> {
        self.builtin_fn_index.keys().copied().collect()
    }

    #[must_use]
    /// Builtin Fn Id.
    pub fn builtin_fn_id(&self, id: FnDefId) -> Option<(AdtId, Name)> {
        self.builtin_fn_index.get(&id).copied()
    }

    /// Reverse-lookup: find a builtin method's `FnDefId` by receiver
    /// `AdtId` and method name (e.g. `(AdtId(1020), "as_slice")` ->
    /// `FnDefId(9144)`). Linear scan over `builtin_fn_index`, which is
    /// O(hundreds) — call sites are compile-time lookups during lowering,
    /// not per-instruction hot paths.
    ///
    /// Exists to replace a *hardcoded* builtin id at
    /// `glyim-lower/src/lower_rvalue.rs` (the for-loop desugaring's
    /// synthetic `Vec::as_slice` call). The hardcode was correct only so
    /// long as no code changed the registration order in
    /// `TyCtxMut::register_builtin_methods` — any added or removed entry
    /// silently shifted the id and produced `undefined symbol
    /// __glyim_fn_XXXX` at link time. This lookup makes the dependency
    /// explicit and the failure mode a clean `None` (`.expect` in the
    /// caller with a clear message).
    #[must_use]
    pub fn builtin_method_fn_id(&self, adt: AdtId, method_name: &str) -> Option<FnDefId> {
        self.builtin_fn_index
            .iter()
            .find(|(_, (a, n))| *a == adt && self.name_str(*n) == method_name)
            .map(|(id, _)| *id)
    }

    /// Inherent (non-trait) impl method lookup for `Type::method(args)`
    /// path calls on concrete ADTs.
    #[must_use]
    pub fn inherent_method(&self, adt_id: AdtId, name: Name) -> Option<FnDefId> {
        self.inherent_method_fns.get(&(adt_id, name)).copied()
    }

    /// Name-keyed inherent-method lookup.
    #[must_use]
    pub fn inherent_method_by_name(&self, type_name: Name, method_name: Name) -> Option<FnDefId> {
        self.inherent_methods_by_name
            .get(&(type_name, method_name))
            .copied()
    }

    /// Name of the C symbol for an `extern` function, if this id names one.
    /// CONST-FN-REGISTRY: the name of a compiler-known value fn
    /// (`size_of`/`align_of`/`needs_drop`), or `None`.
    pub fn const_fn_name(&self, id: FnDefId) -> Option<&str> {
        self.const_fns.get(&id).map(String::as_str)
    }

    /// Extern Fn Name.
    pub fn extern_fn_name(&self, id: FnDefId) -> Option<&str> {
        self.extern_fns.get(&id).map(String::as_str)
    }

    /// The value type of a constant definition (e.g. `i32` for
    /// `const X: i32 = ...`). Populated by typeck when checking the const.
    #[must_use]
    pub fn const_ty(&self, def_id: ConstDefId) -> Option<Ty> {
        self.const_tys.get(&def_id).copied()
    }

    /// The value type of a static item (e.g. `i32` for
    /// `static X: i32 = ...`). Populated by typeck when checking the
    /// static; consumed by `check_path` so a bare static path resolves
    /// to `thir::ExprKind::StaticRef` with the right type.
    #[must_use]
    pub fn static_ty(&self, def_id: StaticDefId) -> Option<Ty> {
        self.static_tys.get(&def_id).copied()
    }

    /// Whether the static with the given def id is `static mut`.
    #[must_use]
    pub fn static_is_mut(&self, def_id: StaticDefId) -> bool {
        self.static_is_mut.get(&def_id).copied().unwrap_or(false)
    }

    /// `closure_sig`.
    #[must_use]
    pub fn closure_sig(&self, closure_id: ClosureId) -> Option<&FnSig> {
        self.closure_sigs.get(&closure_id)
    }

    /// Recover the synthetic `AdtId` for a closure's captured environment.
    #[must_use]
    pub fn closure_adt(&self, closure_id: ClosureId) -> Option<AdtId> {
        self.closure_adt_map.get(&closure_id).copied()
    }

    /// `body_ty`.
    #[must_use]
    pub fn body_ty(&self, def_id: LocalDefId) -> Option<Ty> {
        self.body_tys.get(&def_id).copied()
    }

    /// `variant_type`.
    ///
    /// CT-2 M3.4: a missing variant type is an unknown fill (nothing
    /// was diagnosed), not a reported error.
    #[must_use]
    pub fn variant_type(&self, adt_id: AdtId, variant_idx: u32) -> Ty {
        self.variant_types
            .get(&adt_id)
            .and_then(|vts| vts.get(variant_idx as usize).copied())
            .unwrap_or(Ty::UNKNOWN)
    }
}

impl TypeLookup for TyCtx {
    fn has_drop_impl(&self, adt_id: AdtId) -> bool {
        self.drop_impls.contains(&adt_id)
    }
    fn ty_kind(&self, ty: Ty) -> &TyKind {
        self.ty_kind(ty)
    }
    fn ty_flags(&self, ty: Ty) -> TypeFlags {
        self.ty_flags(ty)
    }
    fn substitution_args(&self, sub: Substitution) -> &[GenericArg] {
        self.substitution_args(sub)
    }
    fn name_str(&self, name: Name) -> &str {
        self.resolver.resolve(name)
    }
    fn unknown_ty(&self) -> Ty {
        Ty::UNKNOWN
    }
    fn is_interior_mutable_adt(&self, adt_id: AdtId) -> bool {
        self.interior_mutable_adt_ids.contains(&adt_id)
    }
    fn adt_def(&self, adt_id: AdtId) -> Option<&AdtDef> {
        self.adt_defs.get(&adt_id)
    }
    fn opaque_hidden_ty(&self, id: OpaqueTyId) -> Option<Ty> {
        self.opaque_hidden.get(&id).copied()
    }
    fn field_ty(&self, adt_id: AdtId, field_idx: usize) -> Ty {
        if let Some(def) = self.adt_defs.get(&adt_id) {
            return def
                .fields
                .as_slice()
                .get(field_idx)
                .map_or_else(|| self.unknown_ty(), |f| f.ty);
        }
        if let Some(repr) = self.adt_reprs.get(&adt_id) {
            return repr
                .field_tys
                .get(field_idx)
                .copied()
                .unwrap_or_else(|| self.unknown_ty());
        }
        self.unknown_ty()
    }

    fn intern_ty(&self, kind: TyKind) -> Ty {
        TyCtx::mk_ty(self, kind)
    }

    fn subst_ty_in(&self, ty: Ty, subst: Substitution) -> Ty {
        self.subst_ty_recursive(ty, subst)
    }
}
impl TyCtx {
    /// Get the trait definition by ID.
    #[must_use]
    pub fn trait_def(&self, id: glyim_core::def_id::TraitDefId) -> Option<&crate::TraitDef> {
        self.trait_defs.get(&id)
    }

    /// Whether `concrete_ty` has a registered `impl trait_def_id for
    /// concrete_ty` (any of the `Self` / `&Self` / `&mut Self` key shapes,
    /// mirroring `resolve_trait_method`). This is the gate for dyn`Trait`
    /// unsizing: a concrete type may coerce to `dyn Trait` only when this
    /// holds. An impl providing no methods does not appear in
    /// `impl_method_fns`; such traits have no vtable slots to dispatch
    /// through, and the unconstrained check in `resolve_trait_method`'s
    /// callers remains their (empty) enforcement face.
    #[must_use]
    pub fn implements_trait(
        &self,
        trait_def_id: glyim_core::def_id::TraitDefId,
        concrete_ty: Ty,
    ) -> bool {
        let mut base = concrete_ty;
        while let TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        let candidates = [
            base,
            self.mk_ref(Region::Erased, base, Mutability::Not),
            self.mk_ref(Region::Erased, base, Mutability::Mut),
        ];
        candidates
            .iter()
            .any(|c| self.impl_method_fns.contains_key(&(trait_def_id, *c)))
    }
}
