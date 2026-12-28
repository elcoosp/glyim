use crate::adt_def::*;
use crate::auto_trait::*;
use crate::const_val::ConstKind;
use crate::display::TypeLookup;
use crate::flags::*;
use crate::fn_sig::FnSig;
use crate::lang_items::{LangItem, LangItems};
use crate::region::Region;
use crate::substitution::*;
use crate::ty::*;
use crate::type_arena::TypeArena;
use glyim_core::arena::IndexVec;
use glyim_core::def_id::{
    AdtId, ClosureId, ConstDefId, CrateId, DefId, FnDefId, LocalDefId, OpaqueTyId, StaticDefId,
};
use glyim_core::interner::{Interner, Name};
use glyim_core::primitives::{IntTy, Mutability, UintTy};
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

/// `TyCtxMut`.
pub struct TyCtxMut {
    /// Shared, canonical type table for this compilation (see `type_arena`).
    /// Held as an `Arc` so `Ty`/`Substitution` handles stay valid across every
    /// `TyCtx`/`TyCtxMut` view of the compilation — the fix for the
    /// cross-context handle-validity ("aliasing") class of bugs — while the
    /// arena itself is freed when the last view of the compilation drops.
    /// (Historically this was a `Box::leak`ed `&'static`, which retained the
    /// whole type table for the process lifetime — one leak per compilation,
    /// ~40MB+ per stdlib compile, `OOMing` long test runs.)
    pub(crate) arena: std::sync::Arc<TypeArena>,
    regions: IndexVec<RegionVid, Region>,
    resolver: Interner,
    auto_trait_registry: AutoTraitRegistry,
    deref_registry: crate::deref::DerefRegistry,
    adt_reprs: FxHashMap<AdtId, AdtRepr>,
    opaque_hidden: FxHashMap<OpaqueTyId, Ty>,
    interior_mutable_adt_ids: FxHashSet<AdtId>,
    interior_mutability_cache: FxHashMap<AdtId, bool>,
    /// Bumped on every `register_adt`. The interior-mutability cache is invalidated
    /// (cleared) whenever the set of registered ADTs changes, so a query made before
    /// a `Cell`-containing field was registered cannot return a stale `false`.
    adt_generation: u64,
    adt_defs: FxHashMap<AdtId, AdtDef>,
    /// Maps an ADT's (HIR-interned) name to its `AdtId`. Populated alongside
    /// `adt_defs` by `register_adt_with_name` so that ADT *type* resolution
    /// (`resolve_name_to_adt_ty`) can find user ADTs by name even though the
    /// HIR and def-map use distinct interners (the def-map scope is keyed by
    /// the def-map interner, which differs from the HIR/typeck interner).
    /// Plan unstub-5 P5.
    adt_by_name: FxHashMap<Name, AdtId>,

    pub(crate) trait_defs: FxHashMap<glyim_core::def_id::TraitDefId, crate::TraitDef>,
    /// Maps a trait's (interned) name to its `TraitDefId`. Populated alongside
    /// `trait_defs` by `register_trait_with_name` so that trait *type*
    /// resolution (`resolve_impl_header`, `resolve_path_to_trait_def_id`) can
    /// find builtin/lang traits (`Future`, `Drop`, `Deref`, `Clone`, …) by name
    /// even though they are not declared in the user's source (plan:
    /// stdlib-compile). Without this, `impl Future for X` / `T: Clone` fail to
    /// resolve because the def-map only contains user-declared traits.
    pub trait_by_name: FxHashMap<Name, glyim_core::def_id::TraitDefId>,

    /// Maps a type-alias name (`Result`, …) to its formal parameters
    /// `(index, name)` and a *template* `Ty` of the RHS with those formals
    /// left as `TyKind::Param`. Populated from user `type X<..> = ..;`
    /// declarations during pipeline setup so `resolve_name_to_adt_ty` can
    /// expand 1-argument usages (`Result<usize>`) into the full RHS
    /// (`Result<usize, Error>`). stdlib-completion.
    pub type_aliases: FxHashMap<Name, (Vec<(u32, Name)>, Ty)>,

    variant_types: FxHashMap<AdtId, Vec<Ty>>,
    fn_sigs: FxHashMap<FnDefId, FnSig>,
    /// Tracks whether a free function is declared `unsafe fn` (§3.5.30).
    /// Populated only by the `pre_register_fn_sigs_in_module` path today —
    /// impl methods and trait methods are not yet registered (MVP limitation,
    /// documented in `KNOWN_GAPS.md`). Lookups on unregistered `FnDefId`s
    /// return `false` ("safe by default").
    is_unsafe_fn: FxHashMap<FnDefId, bool>,
    /// §3.5.30 framework: per-lint levels (from `Database::lints()`).
    /// Missing entries default to `Warn` in `lint_level`.
    lints: glyim_core::lint::LintMap,
    const_tys: FxHashMap<ConstDefId, Ty>,
    static_tys: FxHashMap<StaticDefId, Ty>,
    static_is_mut: FxHashMap<StaticDefId, bool>,
    closure_sigs: FxHashMap<ClosureId, FnSig>,
    body_tys: FxHashMap<LocalDefId, Ty>,
    /// Registry of compiler-known builtin types/traits (Option, Range, Drop,
    /// …). The single source of truth that replaces scattered hardcoded
    /// AdtId/DefId constants across the compiler. See `lang_items.rs`.
    lang_items: LangItems,
    /// Counter for compiler-synthesized ADT ids (closures, etc.). Seeded far
    /// above any user-defined ADT id and the 1000-1005 builtin range ids so it
    /// can never collide.
    synthetic_adt_counter: usize,
    /// Maps a closure's `ClosureId` to the synthetic `AdtId` representing its
    /// captured environment. Populated by `register_closure` so downstream
    /// passes (e.g. the DWARF debug-info pass) can recover the per-capture
    /// field types from a `TyKind::Closure` value. Real closure types are
    /// `TyKind::Adt(closure_adt, _)`; this map also covers the `TyKind::Closure`
    /// representation used in tests and downstream reads.
    closure_adt_map: FxHashMap<ClosureId, AdtId>,
    /// Concrete associated-type projection table: `(impl_self_ty, trait_def_id)`
    /// → `[(assoc_name, defining_ty)]`. Populated during the impl-registration
    /// loop from `HIR ImplItem.associated_types` so that `Self::Output` /
    /// `Type::Output` can be resolved to its defining type (plan unstub-5 P5).
    /// Resolved via `resolve_associated_type`.
    pub(crate) impl_assoc_types: FxHashMap<(Ty, glyim_core::def_id::TraitDefId), Vec<(Name, Ty)>>,

    /// Parameter-name → trait-def-ids for generic params bound by
    /// `T: Trait` (inline `fn f<T: Trait>` or `where T: Trait`). Populated
    /// during `typeck_crate` from every function's `generic_params` /
    /// `where_clauses` so that associated-type projection and method dispatch
    /// on a generic receiver (`F::Output`, `f.poll()`) can find the bound
    /// trait without a full trait solver (plan unstub-5 P5). Name-keyed and
    /// crate-wide; sufficient because parameter names are interned and unique
    /// within a function. Stores `(trait_name, trait_def_id)` so the generic
    /// method-dispatch fallback can match the HIR trait by *name* (avoiding
    /// the `TraitDefId`/`LocalDefId` interner misalignment that otherwise
    /// drops the candidate).
    pub param_bounds: FxHashMap<Name, Vec<(Name, glyim_core::def_id::TraitDefId)>>,
    /// Parenthesized `Fn`/`FnMut`/`FnOnce` bound signatures, keyed by the
    /// *bounded type parameter's* name. `fn call<F: FnOnce() -> i32>(f: F)`
    /// records `F -> fn() -> i32` here; the `Expr::Call` handler reads it to
    /// type `f()` without a concrete `FnDefId`.
    pub fn_trait_sigs: FxHashMap<Name, crate::FnSig>,

    /// `AdtId`s with an explicit `Drop` impl (or owning builtins). Mirrors the
    /// `drop_impls` set on the frozen `TyCtx`, consulted by `needs_drop`.
    drop_impls: FxHashSet<AdtId>,
    /// Concrete trait-method dispatch table (mirrors `TyCtx::impl_method_fns`).
    /// Populated during `typeck_crate` from `impl Trait for Type` items;
    /// carried into the frozen `TyCtx` for monomorphization / interpreter
    /// devirtualization.
    /// Keyed on `(trait, Self type)` rather than `(trait, AdtId)` so that
    /// `impl Trait for <primitive>` (e.g. `impl FromStr for i32`) is
    /// representable — primitives have no `AdtId`. Primitive `Ty`s are stable
    /// const handles (`Ty::I32`, `Ty::U32`, …), so they key correctly.
    pub(crate) impl_method_fns:
        FxHashMap<(glyim_core::def_id::TraitDefId, Ty), FxHashMap<Name, FnDefId>>,

    /// Builtin inherent-method table: `(receiver_adt_id, method_name)` →
    /// `(synthetic FnDefId, method FnSig)`. Populated in `register_builtin_ranges`
    /// for the builtin collection/enum types (`Vec`, `String`, `Result`,
    /// `Option`, …) whose methods the stdlib calls but which have no user
    /// `impl` block. The `FnSig`'s generic params are expressed as
    /// `TyKind::Param(i)` referring to the *receiver's* generic arguments
    /// (0 = `T`, 1 = `E` for `Result`); the call site instantiates them against
    /// the receiver's substitution. stdlib-completion.
    pub builtin_method_fns: FxHashMap<(AdtId, Name), (FnDefId, FnSig)>,
    /// Inherent (non-trait) impl methods: `(Self AdtId, method name) -> FnDefId`.
    /// Populated during typeck's `impl` scan for `impl Type { fn foo() }`
    /// blocks (no `trait_ref`). Consulted by path-call resolution to turn
    /// `Type::foo(args)` into a real `FnRef` instead of an `Err` sentinel.
    pub inherent_method_fns: FxHashMap<(AdtId, Name), FnDefId>,
    /// By-name mirror of `inherent_method_fns`: `(TypeName, MethodName) -> FnDefId`.
    /// Needed because the same source ADT is sometimes canonicalized to a
    /// different `AdtId` at registration vs. lookup (or is a `TyKind::String`
    /// / slice primitive, not an ADT at all).
    pub inherent_methods_by_name: FxHashMap<(Name, Name), FnDefId>,
    /// Extern C symbol names for `extern` function declarations.
    pub extern_fns: FxHashMap<FnDefId, String>,
    /// CONST-FN-REGISTRY: free functions with a compiler-known value
    /// (`mem::size_of`, `align_of`, `needs_drop`, …), keyed by their
    /// `FnDefId`. Lowering folds a call to one of these into an integer
    /// constant using the call's generic substitution. Populated in
    /// `pre_register_fn_sigs_in_module` alongside `extern_fns`.
    pub const_fns: FxHashMap<FnDefId, String>,
    /// Builtin inherent methods on *primitive* numeric receivers
    /// (`u64::checked_add`, `u32::saturating_sub`, …), keyed on the receiver's
    /// `Ty`. Primitive types are not ADTs, so they cannot share
    /// `builtin_method_fns`'s `AdtId` key.
    pub primitive_method_fns: FxHashMap<(Ty, Name), (FnDefId, FnSig)>,
    /// Counter for synthetic `FnDefId`s handed out to builtin methods.
    /// Allocated *downward* from `u32::MAX - 100` (see
    /// `SYNTHETIC_FN_BASE` in glyim-core): user fn ids are def-map-local
    /// indices allocated upward from 0, so the ranges cannot collide in
    /// practice. (The previous upward-from-9000 scheme collided with
    /// the 9000th user definition.)
    next_builtin_fn_id: usize,
    next_ctor_fn_id: usize,
}

impl TyCtxMut {
    /// new.
    #[must_use]
    pub fn new(resolver: Interner) -> Self {
        // One canonical type arena per compilation, shared by every
        // TyCtx/TyCtxMut derived from this one and freed when the last of them
        // drops (Arc keeps the handles valid without a process-lifetime leak).
        let arena = std::sync::Arc::new(TypeArena::new());
        let mut ctx = Self {
            arena,
            regions: IndexVec::new(),
            resolver,
            auto_trait_registry: AutoTraitRegistry::new(),
            deref_registry: crate::deref::DerefRegistry::new(),
            adt_reprs: FxHashMap::default(),
            opaque_hidden: FxHashMap::default(),
            interior_mutable_adt_ids: FxHashSet::default(),
            interior_mutability_cache: FxHashMap::default(),
            adt_generation: 0,
            adt_defs: FxHashMap::default(),
            adt_by_name: FxHashMap::default(),
            trait_defs: FxHashMap::default(),
            trait_by_name: FxHashMap::default(),
            type_aliases: FxHashMap::default(),
            variant_types: FxHashMap::default(),
            fn_sigs: FxHashMap::default(),
            is_unsafe_fn: FxHashMap::default(),
            lints: glyim_core::lint::LintMap::default(),
            const_tys: FxHashMap::default(),
            static_tys: FxHashMap::default(),
            static_is_mut: FxHashMap::default(),
            closure_sigs: FxHashMap::default(),
            closure_adt_map: FxHashMap::default(),
            impl_assoc_types: FxHashMap::default(),
            param_bounds: FxHashMap::default(),
            fn_trait_sigs: FxHashMap::default(),
            body_tys: FxHashMap::default(),
            lang_items: LangItems::default(),
            synthetic_adt_counter: 2_000_000,
            drop_impls: FxHashSet::default(),
            impl_method_fns: FxHashMap::default(),
            builtin_method_fns: FxHashMap::default(),
            inherent_method_fns: FxHashMap::default(),
            inherent_methods_by_name: FxHashMap::default(),
            extern_fns: FxHashMap::default(),
            const_fns: FxHashMap::default(),
            primitive_method_fns: FxHashMap::default(),
            next_builtin_fn_id: (u32::MAX - 100) as usize,
            next_ctor_fn_id: 500_000,
        };
        // sentinels
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Unknown).to_raw(),
            Ty::UNKNOWN.to_raw(),
            "Ty::UNKNOWN sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Never).to_raw(),
            Ty::NEVER.to_raw(),
            "Ty::NEVER sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Unit).to_raw(),
            Ty::UNIT.to_raw(),
            "Ty::UNIT sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Bool).to_raw(),
            Ty::BOOL.to_raw(),
            "Ty::BOOL sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Uint(UintTy::U8)).to_raw(),
            Ty::U8.to_raw(),
            "Ty::U8 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Uint(UintTy::U16)).to_raw(),
            Ty::U16.to_raw(),
            "Ty::U16 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Uint(UintTy::U32)).to_raw(),
            Ty::U32.to_raw(),
            "Ty::U32 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Uint(UintTy::U64)).to_raw(),
            Ty::U64.to_raw(),
            "Ty::U64 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Uint(UintTy::Usize)).to_raw(),
            Ty::USIZE.to_raw(),
            "Ty::USIZE sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Int(IntTy::I8)).to_raw(),
            Ty::I8.to_raw(),
            "Ty::I8 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Int(IntTy::I16)).to_raw(),
            Ty::I16.to_raw(),
            "Ty::I16 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Int(IntTy::I32)).to_raw(),
            Ty::I32.to_raw(),
            "Ty::I32 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Int(IntTy::I64)).to_raw(),
            Ty::I64.to_raw(),
            "Ty::I64 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Int(IntTy::Isize)).to_raw(),
            Ty::ISIZE.to_raw(),
            "Ty::ISIZE sentinel mismatch"
        );
        // Script 452: seed the float primitives so an unconstrained
        // unsuffixed float literal (which is now an `Infer(Float)` var,
        // per commit ad48841c) can default to `Ty::F64` during zonk,
        // mirroring how `Infer(Int)` defaults to `Ty::I32`.
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Float(glyim_core::primitives::FloatTy::F32))
                .to_raw(),
            Ty::F32.to_raw(),
            "Ty::F32 sentinel mismatch"
        );
        assert_eq!(
            ctx.alloc_ty_internal(TyKind::Float(glyim_core::primitives::FloatTy::F64))
                .to_raw(),
            Ty::F64.to_raw(),
            "Ty::F64 sentinel mismatch"
        );
        ctx.register_builtin_ranges();
        ctx
    }

    /// Build a `TyCtxMut` that shares `ctx`'s canonical type arena (so any type
    /// it allocates is valid in `ctx` and every other view). Carries over the
    /// maps that drop-glue elaboration consults (`drop_impls`, `adt_defs`,
    /// `adt_reprs`, interior-mutability). The synthetic-ADT bookkeeping and
    /// name/param caches are reset to defaults: elaboration does not register
    /// new ADTs by name, so losing that transient state is safe.
    /// Create a mutable view that **shares** `ctx`'s canonical `&'static`
    /// type arena (and all registered defs). Unlike [`TyCtxMut::new`], which
    /// leaks a brand-new arena, this keeps every `Ty`/`Substitution` handle
    /// valid across the `TyCtx`/`TyCtxMut` boundary — essential when the
    /// substituted types must later be read back through the original frozen
    /// `TyCtx` (e.g. during codegen of a monomorphized body). Using `new`
    /// here produces stale handles that manifest as `UnknownType`/`type_arena`
    /// out-of-bounds errors.
    #[must_use]
    pub fn from_ty_ctx(ctx: &super::ty_ctx::TyCtx) -> Self {
        Self {
            is_unsafe_fn: FxHashMap::default(),
            lints: glyim_core::lint::LintMap::default(),
            arena: std::sync::Arc::clone(&ctx.arena),
            regions: ctx.regions.clone(),
            resolver: ctx.resolver.clone(),
            auto_trait_registry: ctx.auto_trait_registry.clone(),
            deref_registry: ctx.deref_registry.clone(),
            adt_reprs: ctx.adt_reprs.clone(),
            opaque_hidden: ctx.opaque_hidden.clone(),
            interior_mutable_adt_ids: ctx.interior_mutable_adt_ids.clone(),
            interior_mutability_cache: FxHashMap::default(),
            adt_generation: 0,
            adt_defs: ctx.adt_defs.clone(),
            adt_by_name: ctx.adt_by_name.clone(),
            trait_defs: ctx.trait_defs.clone(),
            trait_by_name: ctx.trait_by_name.clone(),
            type_aliases: FxHashMap::default(),
            variant_types: ctx.variant_types.clone(),
            fn_sigs: ctx.fn_sigs.clone(),
            const_tys: ctx.const_tys.clone(),
            static_tys: ctx.static_tys.clone(),
            static_is_mut: ctx.static_is_mut.clone(),
            closure_sigs: ctx.closure_sigs.clone(),
            closure_adt_map: ctx.closure_adt_map.clone(),
            impl_assoc_types: ctx.impl_assoc_types.clone(),
            param_bounds: FxHashMap::default(),
            fn_trait_sigs: FxHashMap::default(),
            body_tys: ctx.body_tys.clone(),
            lang_items: ctx.lang_items.clone(),
            synthetic_adt_counter: 2_000_000,
            drop_impls: ctx.drop_impls.clone(),
            impl_method_fns: ctx.impl_method_fns.clone(),
            builtin_method_fns: FxHashMap::default(),
            inherent_method_fns: FxHashMap::default(),
            inherent_methods_by_name: FxHashMap::default(),
            extern_fns: FxHashMap::default(),
            const_fns: FxHashMap::default(),
            primitive_method_fns: FxHashMap::default(),
            next_builtin_fn_id: (u32::MAX - 100) as usize,
            next_ctor_fn_id: 500_000,
        }
    }

    fn alloc_ty_internal(&mut self, kind: TyKind) -> Ty {
        let flags = compute_flags(&kind, self, 0);
        self.arena.alloc_ty(kind, flags)
    }

    /// `alloc_ty`.
    pub fn alloc_ty(&mut self, kind: TyKind) -> Ty {
        self.alloc_ty_internal(kind)
    }

    /// `ty_kind`.
    #[must_use]
    pub fn ty_kind(&self, ty: Ty) -> &TyKind {
        self.arena.ty_kind(ty)
    }

    /// The shared, canonical [`TypeArena`] every view of this compilation
    /// resolves handles through (see [`TyCtx::shared_arena`]).
    #[must_use]
    pub fn shared_arena(&self) -> &std::sync::Arc<TypeArena> {
        &self.arena
    }

    /// Mechanically dereference a type for auto-deref in method resolution.
    /// Delegates to the canonical `TyCtx::deref_ty` (de-stubbing plan §9.1).
    #[must_use]
    pub fn deref_ty(&self, ty: Ty) -> Option<Ty> {
        self.freeze().deref_ty(ty)
    }

    /// `ty_flags`.
    #[must_use]
    pub fn ty_flags(&self, ty: Ty) -> TypeFlags {
        self.arena.ty_flags(ty)
    }

    /// `intern_substitution`.
    pub fn intern_substitution(&mut self, args: Vec<GenericArg>) -> Substitution {
        self.arena.intern_substitution(args)
    }

    /// `substitution_args`.
    #[must_use]
    pub fn substitution_args(&self, sub: Substitution) -> &[GenericArg] {
        self.arena.substitution_args(sub)
    }

    /// `mk_ty`.
    pub fn mk_ty(&mut self, kind: TyKind) -> Ty {
        self.alloc_ty(kind)
    }

    /// Substitute generic type parameters (`TyKind::Param`) inside `ty` using
    /// `subst`, which maps a parameter's `index` to its replacement type.
    /// Used for generic call / instantiation: when a generic function
    /// `fn id<T>(x: T) -> T` is called with a concrete argument, each formal
    /// parameter type (which may carry `T`) is matched against the argument
    /// type to build `subst`, and the return type is instantiated through it
    /// (plan unstub-5 P5: generic call instantiation).
    ///
    /// Substitution maps are `FxHashMap`s (CT-9 M3.9): the walk never
    /// inspects the hash, and the fixed Fx keys keep the compiler
    /// deterministic by construction.
    pub fn subst_ty(&mut self, ty: Ty, subst: &rustc_hash::FxHashMap<u32, GenericArg>) -> Ty {
        self.subst_ty_depth(ty, subst, 0)
    }

    /// Depth-guarded substitution. See `subst_ty` for the public API.
    ///
    /// `depth` is threaded explicitly rather than stored on `self` because
    /// `subst_ty` is called re-entrantly from many paths (including from
    /// inside its own arms), and a `&mut self` field would require careful
    /// save/restore across early returns. Threading it as an argument makes
    /// the invariant trivially correct.
    ///
    /// The guard fires at `depth >= 64`. A self-referential substitution
    /// (`{0: <Param(0) as Tr>::X}`) — produced when a call-site substitution
    /// replaces `T` with a projection whose *self* is that same `T` —
    /// otherwise recurses forever and overflows the stack. 64 levels is
    /// deeper than any legitimate chain; returning the type unchanged at the
    /// limit preserves semantics for all valid inputs.
    fn subst_ty_depth(
        &mut self,
        ty: Ty,
        subst: &rustc_hash::FxHashMap<u32, GenericArg>,
        depth: u32,
    ) -> Ty {
        if depth >= 64 {
            return ty;
        }
        if subst.is_empty() {
            return ty;
        }
        let kind = self.ty_kind(ty).clone();

        match kind {
            TyKind::Param(pt) => {
                if let Some(repl) = subst.get(&pt.index) {
                    match repl {
                        GenericArg::Ty(t) => *t,
                        GenericArg::Const(_) => ty,
                        GenericArg::Lifetime(_) => ty,
                    }
                } else {
                    ty
                }
            }
            TyKind::Ref(region, inner, mutability) => {
                let new_inner = self.subst_ty_depth(inner, subst, depth + 1);
                self.mk_ref(region, new_inner, mutability)
            }
            TyKind::RawPtr(inner, mutability) => {
                // Raw pointers must be substituted through their pointee. The
                // builtin `UnsafeCell::get -> *mut T` table entry stores the
                // return as `*mut Param(0)`; without this arm `subst_ty` fell
                // through to the catch-all and returned the unsubstituted
                // `*mut T`, so `self.inner.get()` on a `UnsafeCell<Inner>`
                // field produced `*mut T` (the impl's own generic param) and
                // later unified against `&Inner` as `T vs Inner`. This was
                // the root cause of the entire `T vs Adt` cluster in sync.g.
                let new_inner = self.subst_ty_depth(inner, subst, depth + 1);
                self.mk_ty(TyKind::RawPtr(new_inner, mutability))
            }
            TyKind::Adt(adt_id, substs) => {
                let args: Vec<GenericArg> = self.substitution_args(substs).to_vec();
                let new_args: Vec<GenericArg> = args
                    .into_iter()
                    .map(|a| match a {
                        GenericArg::Ty(t) => {
                            GenericArg::Ty(self.subst_ty_depth(t, subst, depth + 1))
                        }
                        other => other,
                    })
                    .collect();
                let new_substs = self.intern_substitution(new_args);
                self.mk_adt(adt_id, new_substs)
            }
            TyKind::Tuple(substs) => {
                let args: Vec<GenericArg> = self.substitution_args(substs).to_vec();
                let new_args: Vec<GenericArg> = args
                    .into_iter()
                    .map(|a| match a {
                        GenericArg::Ty(t) => {
                            GenericArg::Ty(self.subst_ty_depth(t, subst, depth + 1))
                        }
                        other => other,
                    })
                    .collect();
                let new_substs = self.intern_substitution(new_args);
                self.mk_tuple(new_substs)
            }
            TyKind::FnDef(id, substs) => {
                let args: Vec<GenericArg> = self.substitution_args(substs).to_vec();
                let new_args: Vec<GenericArg> = args
                    .into_iter()
                    .map(|a| match a {
                        GenericArg::Ty(t) => {
                            GenericArg::Ty(self.subst_ty_depth(t, subst, depth + 1))
                        }
                        other => other,
                    })
                    .collect();
                let new_substs = self.intern_substitution(new_args);
                self.mk_ty(TyKind::FnDef(id, new_substs))
            }
            TyKind::FnPtr(sig) => {
                // Function-pointer types MUST be substituted through their
                // inputs and output. The builtin-method table stores closure
                // arguments as `fn(Param(0)) -> Param(2)`, and the receiver's
                // own substitution is applied in `try_builtin_method` before
                // the signature is stored for the `MethodCall` arm's
                // arg-expectation pass. Without this arm `subst_ty` treated
                // the whole `FnPtr` as opaque, so a closure passed to
                // `Result<M, E>::map(..)` saw its parameter typed as the
                // *rigid* `Param(T)` instead of the receiver's concrete
                // element (`M`) — producing "field access on non-ADT,
                // non-tuple type" inside the closure body.
                let inputs: Vec<GenericArg> = self
                    .substitution_args(sig.inputs)
                    .to_vec()
                    .into_iter()
                    .map(|a| match a {
                        GenericArg::Ty(t) => {
                            GenericArg::Ty(self.subst_ty_depth(t, subst, depth + 1))
                        }
                        other => other,
                    })
                    .collect();
                let new_inputs = self.intern_substitution(inputs);
                let new_output = self.subst_ty_depth(sig.output, subst, depth + 1);
                self.mk_ty(TyKind::FnPtr(crate::FnSig {
                    inputs: new_inputs,
                    output: new_output,
                    c_variadic: sig.c_variadic,
                    unsafety: sig.unsafety,
                    abi: sig.abi,
                }))
            }
            TyKind::Projection(proj) => {
                // Plan unstub-5 P5: substitute the projection's self type. When
                // the substituted self type becomes a concrete ADT that has a
                // registered impl for the bound trait, normalize the projection
                // to the concrete associated type (e.g. `F::Output` with
                // `F = AddOne` -> `i32`). This is what lets `block_on<F>`'s
                // return type `F::Output` resolve to the caller's concrete type
                // at the call site.
                let trait_ref = proj.trait_ref;
                let self_ty = self.substitution_args(trait_ref.substs).first().cloned();
                let new_self = match self_ty {
                    Some(GenericArg::Ty(t)) => self.subst_ty_depth(t, subst, depth + 1),
                    Some(_) | None => {
                        // No self type to substitute; keep the projection as-is.
                        return ty;
                    }
                };
                // If the self type is unchanged (no substitution applied), keep
                // the original projection.
                let changed = match self_ty {
                    Some(GenericArg::Ty(orig)) => orig != new_self,
                    _ => false,
                };
                if !changed {
                    return ty;
                }
                let new_args = vec![GenericArg::Ty(new_self)];
                let new_substs = self.intern_substitution(new_args);
                let new_trait_ref = crate::predicate::TraitRef {
                    def_id: trait_ref.def_id,
                    substs: new_substs,
                };
                let new_proj = ProjectionTy {
                    trait_ref: new_trait_ref,
                    item_name: proj.item_name,
                };
                // Attempt normalization: only succeeds when `new_self` is a
                // concrete type with a registered associated-type impl.
                if let Some(resolved) =
                    self.resolve_associated_type(new_self, trait_ref.def_id, proj.item_name)
                {
                    // The impl's associated type is frequently expressed in terms
                    // of the impl's own generic parameters (e.g.
                    // `impl<T> Future for Ready<T> { type Output = T }` registers
                    // `Output = T`). After resolving we must substitute those impl
                    // parameters with the concrete type arguments carried by
                    // `new_self` (e.g. `Ready<i32>` -> `T := i32`), otherwise the
                    // projection normalizes to a dangling `Param` and unification
                    // against the caller's concrete type fails.
                    let impl_subst =
                        self.impl_param_subst(new_self, trait_ref.def_id, proj.item_name);
                    if impl_subst.is_empty() {
                        resolved
                    } else {
                        self.subst_ty_depth(resolved, &impl_subst, depth + 1)
                    }
                } else {
                    self.mk_ty(TyKind::Projection(new_proj))
                }
            }
            TyKind::Array(inner, len) => {
                // Phase 2 (GLYIM_DESTUB_PLAN): substitute both the element type
                // AND a const-parameter length. Previously the length was left
                // unchanged, so `[T; N]` with `N` a `ConstKind::Param` could not
                // be monomorphized to a concrete length.
                let new_inner = self.subst_ty_depth(inner, subst, depth + 1);
                let new_len = match &len.kind {
                    ConstKind::Param(pc) => {
                        if let Some(GenericArg::Const(c)) = subst.get(&pc.index) {
                            c.clone()
                        } else {
                            len.clone()
                        }
                    }
                    _ => len.clone(),
                };
                self.mk_ty(TyKind::Array(new_inner, new_len))
            }
            TyKind::Slice(inner) => {
                let new_inner = self.subst_ty_depth(inner, subst, depth + 1);
                self.mk_ty(TyKind::Slice(new_inner))
            }
            _ => ty,
        }
    }

    /// `mk_ref`.
    pub fn mk_ref(&mut self, region: Region, ty: Ty, mutability: Mutability) -> Ty {
        self.mk_ty(TyKind::Ref(region, ty, mutability))
    }

    /// `mk_adt`.
    pub fn mk_adt(&mut self, adt_id: AdtId, substs: Substitution) -> Ty {
        self.mk_ty(TyKind::Adt(adt_id, substs))
    }

    /// `mk_tuple`.
    pub fn mk_tuple(&mut self, substs: Substitution) -> Ty {
        self.mk_ty(TyKind::Tuple(substs))
    }

    /// `mk_fn_ptr`.
    pub fn mk_fn_ptr(&mut self, sig: FnSig) -> Ty {
        self.mk_ty(TyKind::FnPtr(sig))
    }

    /// `unknown_ty`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: the tokenless fill kind. This is *not*
    /// an error type — it asserts nothing about diagnostics. Failure
    /// paths must mint an [`glyim_diag::ErrorGuaranteed`]
    /// (`glyim-diag::emit_diag`) and call [`TyCtxMut::alloc_error_ty`]
    /// instead.
    #[must_use]
    pub fn unknown_ty(&self) -> Ty {
        Ty::UNKNOWN
    }

    /// `alloc_error_ty`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: the only way to build an error type.
    /// The [`glyim_diag::ErrorGuaranteed`] must have been minted by an
    /// emitted error-severity diagnostic (`glyim-diag::emit_diag` /
    /// `DiagSink::emit`); interning is structural, and the token is
    /// zero-sized, so every error type collapses to one canonical
    /// arena slot exactly like the old `Ty::UNKNOWN` sentinel did — but
    /// now the slot can only be reached with proof that a diagnostic
    /// was reported.
    pub fn alloc_error_ty(&mut self, guar: glyim_diag::ErrorGuaranteed) -> Ty {
        self.alloc_ty_internal(TyKind::Error(guar))
    }

    /// `error_guar`.
    ///
    /// Extract the carried token from an error type, so propagation
    /// sites (`if a == Ty::UNKNOWN || b == Ty::UNKNOWN { Ty::UNKNOWN }`
    /// today) can re-carry the *original* failure proof instead of
    /// fabricating a fresh error type. `None` for every non-error kind.
    #[must_use]
    pub fn error_guar(&self, ty: Ty) -> Option<glyim_diag::ErrorGuaranteed> {
        match self.ty_kind(ty) {
            TyKind::Error(guar) => Some(*guar),
            _ => None,
        }
    }

    /// `is_error`.
    ///
    /// Kind check replacing the old `ty == Ty::UNKNOWN` handle
    /// comparisons: true only for token-carrying `TyKind::Error`,
    /// never for the `Unknown` fill.
    #[must_use]
    pub fn is_error(&self, ty: Ty) -> bool {
        matches!(self.ty_kind(ty), TyKind::Error(_))
    }

    /// `is_unresolved`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: "no usable type here" — true for both
    /// successor kinds of the old `Ty::UNKNOWN` sentinel (token-carrying
    /// error and tokenless unknown fill). Guard comparisons migrate to
    /// this face.
    #[must_use]
    pub fn is_unresolved(&self, ty: Ty) -> bool {
        matches!(self.ty_kind(ty), TyKind::Error(_) | TyKind::Unknown)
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

    /// `is_copy`. Delegates to the shared `TypeLookup` definition so
    /// the frozen and mutable contexts cannot diverge.
    #[must_use]
    pub fn is_copy(&self, ty: Ty) -> bool {
        <Self as TypeLookup>::is_copy(self, ty)
    }
    /// `new_region_var`.
    pub fn new_region_var(&mut self, initial: Region) -> RegionVid {
        self.regions.push(initial)
    }

    /// `region_var`.
    #[must_use]
    pub fn region_var(&self, vid: RegionVid) -> &Region {
        &self.regions[vid]
    }

    /// `region_var_count`.
    #[must_use]
    pub fn region_var_count(&self) -> usize {
        self.regions.len()
    }

    /// `register_adt_repr`.
    pub fn register_adt_repr(&mut self, adt_id: AdtId, field_tys: Vec<Ty>) {
        self.adt_reprs.insert(adt_id, AdtRepr::new(field_tys));
    }

    /// `register_negative_impl`.
    pub fn register_negative_impl(&mut self, adt_id: AdtId, auto_trait: AutoTrait) {
        self.auto_trait_registry
            .register_negative_impl(adt_id, auto_trait);
    }

    /// `register_manual_impl`.
    pub fn register_manual_impl(&mut self, adt_id: AdtId, auto_trait: AutoTrait) {
        self.auto_trait_registry
            .register_manual_impl(adt_id, auto_trait);
    }

    /// `register_deref_impl` (Phase 5 `GLYIM_DESTUB_PLAN`).
    pub fn register_deref_impl(&mut self, self_ty: Ty, target_ty: Ty) {
        self.deref_registry.register_deref_impl(self_ty, target_ty);
        // Also register a generic template keyed by the self ADT id so that
        // concrete queries (e.g. `Box<Vec<i32>>`) match
        // `impl<T> Deref for Box<T> { type Target = T; }`.
        if let TyKind::Adt(adt_id, sub) = self.ty_kind(self_ty) {
            let self_params: Vec<GenericArg> = self.substitution_args(*sub).to_vec();
            self.deref_registry
                .register_deref_template(*adt_id, self_params, target_ty);
        }
    }

    /// `register_adt`.
    pub fn register_adt(&mut self, id: AdtId, def: AdtDef) {
        if std::env::var("GLYIM_DBG_REGISTER_ADT").is_ok() {
            let prev_params = self.adt_defs.get(&id).map_or(0, |d| d.generic_params.len());
            eprintln!(
                "[REGISTER_ADT_RAW] id={:?} new_params={} prev_params={} kind={:?}",
                id,
                def.generic_params.len(),
                prev_params,
                def.kind,
            );
        }
        // Compute variant types from variants
        let variant_tys: Vec<Ty> = def
            .variants
            .iter()
            .map(|variant| {
                let field_tys: Vec<Ty> = variant.fields.iter().map(|f| f.ty).collect();
                if field_tys.is_empty() {
                    self.unit_ty()
                } else if field_tys.len() == 1 {
                    field_tys[0]
                } else {
                    let args: Vec<GenericArg> = field_tys.into_iter().map(GenericArg::Ty).collect();
                    let subst = self.intern_substitution(args);
                    self.mk_ty(TyKind::Tuple(subst))
                }
            })
            .collect();
        self.variant_types.insert(id, variant_tys);
        self.adt_defs.insert(id, def.clone());
        // T181-PATCHED [TY-27]: recompute interior-mutability *for every
        // already-registered ADT* after the new one lands, iterating to a
        // fixpoint. Previously only the newly-registered ADT was marked, so
        // `struct A { b: B }` declared before `struct B { c: Cell<u8> }`
        // computed A as non-interior-mutable during Pass 1 and never
        // revisited — the cache clear alone didn't help because the
        // per-Ty `HAS_INTERIOR_MUTABILITY` bit was already set.
        self.adt_generation += 1;
        self.interior_mutability_cache.clear();
        // Iterate to fixpoint: recomputing A may unlock B (and vice-versa).
        // At most N passes where N = #adts; in practice 1-2 passes.
        let ids: Vec<AdtId> = self.adt_defs.keys().copied().collect();
        for _ in 0..ids.len().max(1) {
            let mut changed = false;
            for adt_id in &ids {
                let im = self.compute_adt_interior_mutability(*adt_id);
                if im {
                    let before = self.interior_mutable_adt_ids.contains(adt_id);
                    if !before {
                        self.mark_adt_interior_mutable(*adt_id);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Register an ADT together with its (HIR-interned) name, so that ADT *type*
    /// resolution by name (`resolve_name_to_adt_ty`) can find it regardless of
    /// the def-map interner (plan unstub-5 P5).
    ///
    /// Used by `Pipeline::compile_file_with_artifacts`'s forward-reference
    /// pre-pass, which needs the name→id mapping (so impl headers can
    /// resolve their `Self` type) but must NOT shadow the real `AdtDef` that
    /// `typeck_crate` will register later. Writing an empty placeholder
    /// def broke variant matching in the assembled stdlib.
    pub fn register_adt_name(&mut self, name: Name, id: AdtId) {
        self.adt_by_name.insert(name, id);
    }

    /// Register Adt With Name.
    pub fn register_adt_with_name(&mut self, name: Name, id: AdtId, def: AdtDef) {
        if std::env::var("GLYIM_DBG_GLOBAL_ADT").is_ok() {
            let name_str = self.resolve_name_for_debug(name);
            if name_str.contains("Global") || name_str.contains("GLOBAL") {
                eprintln!(
                    "[GLOBAL_ADT] name={} id={:?} kind={:?}",
                    name_str, id, def.kind
                );
            }
        }
        if std::env::var("GLYIM_DBG_REGISTER_ADT").is_ok() {
            let prev_params = self.adt_defs.get(&id).map_or(0, |d| d.generic_params.len());
            let prev_kind = self
                .adt_defs
                .get(&id)
                .map_or_else(|| "<no-entry>".to_string(), |d| format!("{:?}", d.kind));
            let name_str = self.resolve_name_for_debug(name);
            eprintln!(
                "[REGISTER_ADT] name={}({:?}) id={:?} new_params={} prev_params={} new_kind={:?} prev_kind={}",
                name_str,
                name,
                id,
                def.generic_params.len(),
                prev_params,
                def.kind,
                prev_kind,
            );
        }
        self.adt_by_name.insert(name, id);
        self.register_adt(id, def);
    }

    /// Best-effort Name-to-string for debug output. Returns "<unknown>" if the
    /// interner doesn't have an entry — never panics.
    fn resolve_name_for_debug(&self, name: glyim_core::interner::Name) -> String {
        // The interner lives inside TyCtxMut; try the most likely field.
        // If unavailable, fall back to the numeric form.
        format!("{name:?}")
    }

    /// Allocate a fresh compiler-synthesized `AdtId` that cannot collide with
    /// user-defined ADTs or the builtin fixed-id ADTs (ranges, etc.).
    pub fn next_synthetic_adt_id(&mut self) -> AdtId {
        let id = self.synthetic_adt_counter;
        self.synthetic_adt_counter += 1;
        AdtId::from_usize(id)
    }

    /// Register a type alias (`type X<..> = RHS;`) for expansion during type
    /// resolution. `params` carries each formal's `(index, name)`; `template`
    /// is the RHS type with those formals left as `TyKind::Param` so call
    /// sites can substitute concrete arguments via `subst_ty` (stdlib-completion:
    /// `type Result<T> = Result<T, Error>` expands `Result<usize>` → `Result<usize, Error>`).
    pub fn register_type_alias(&mut self, name: Name, params: Vec<(u32, Name)>, template: Ty) {
        self.type_aliases.insert(name, (params, template));
    }

    /// Look up a registered type alias by name (see `register_type_alias`).
    #[must_use]
    pub fn lookup_type_alias(&self, name: Name) -> Option<&(Vec<(u32, Name)>, Ty)> {
        self.type_aliases.get(&name)
    }

    /// Register a nominal ADT representing a closure's captured environment.
    ///
    /// Each distinct closure expression (with a distinct capture set) gets its
    /// own synthetic ADT with one field per captured variable. This gives a
    /// closure a real, concrete `TyKind::Adt` so downstream passes (MIR
    /// lowering, layout, codegen) have a genuine type to work with instead of
    /// an unconstrained inference variable.
    pub fn register_closure(&mut self, capture_tys: Vec<(Name, Ty)>) -> AdtId {
        let id = self.next_synthetic_adt_id();
        let mut field_defs = IndexVec::new();
        for (name, ty) in &capture_tys {
            field_defs.push(FieldDef {
                name: *name,
                ty: *ty,
            });
        }
        let def = AdtDef {
            kind: AdtKind::Struct,
            fields: field_defs.clone(),
            variants: vec![VariantDef {
                name: self.resolver.intern(""),
                style: crate::adt_def::VariantStyle::Unit,
                fields: field_defs,
            }],
            generic_params: vec![],
        };
        self.register_adt(id, def);
        // Record the 1:1 mapping from the synthetic ClosureId (derived from the
        // ADT id) to the ADT so the DWARF debug pass can recover per-capture
        // member types from a `TyKind::Closure` value (Phase 6.2).
        self.closure_adt_map
            .insert(ClosureId::from_usize(id.index()), id);
        id
    }
    /// `adt_def`.
    /// Snapshot of every registered ADT id. Used by post-inference passes
    /// (`glyim_typeck::zonk`) that fold inference variables out of
    /// `AdtDef` field types.
    #[must_use]
    pub fn adt_def_ids(&self) -> Vec<AdtId> {
        self.adt_defs.keys().copied().collect()
    }

    #[must_use]
    /// Adt Def.
    pub fn adt_def(&self, id: AdtId) -> Option<&AdtDef> {
        self.adt_defs.get(&id)
    }

    /// Look up a registered ADT by its (HIR-interned) name. Used by type
    /// resolution so user ADTs resolve regardless of the def-map interner
    /// (plan unstub-5 P5).
    #[must_use]
    pub fn adt_id_by_name(&self, name: Name) -> Option<AdtId> {
        self.adt_by_name.get(&name).copied()
    }

    /// Reverse of `adt_id_by_name`: recover an ADT's source name from its id.
    #[must_use]
    pub fn adt_name_for_id(&self, id: AdtId) -> Option<Name> {
        self.adt_by_name
            .iter()
            .find_map(|(name, aid)| if *aid == id { Some(*name) } else { None })
    }

    /// Resolve a bare variant constructor/value name (`Ok`, `Err`, `Some`,
    /// `None`, `Ready`, …) to its `(AdtId, VariantIdx)`. The stdlib/pre Rust
    /// prelude references enum variants by their bare name (e.g. `Ok(x)`),
    /// not the qualified `Enum::Variant` form, so value-path resolution must
    /// search every registered enum's variant list. Returns the first match
    /// (variant names are unique across the builtins the stdlib relies on).
    #[must_use]
    pub fn variant_by_name(&self, name: Name) -> Option<(AdtId, glyim_core::def_id::VariantIdx)> {
        for (adt_id, def) in &self.adt_defs {
            for (i, v) in def.variants.iter().enumerate() {
                if v.name == name {
                    return Some((*adt_id, glyim_core::def_id::VariantIdx::from_usize(i)));
                }
            }
        }
        None
    }

    /// Number of generic type parameters declared on `adt_id`
    /// (`struct S<T, U>` → 2). Returns 0 for non-generic ADTs and unknown ids.
    /// Drives substitution-arity checking in type resolution (unstub-5 P1.4).
    #[must_use]
    pub fn adt_generic_arity(&self, adt_id: AdtId) -> usize {
        self.adt_defs
            .get(&adt_id)
            .map_or(0, |d| d.generic_params.len())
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

    /// `register_fn_sig`.
    /// Fresh per-call-site `FnDefId` for a variant-ctor registration.
    /// The shared `variant_map` id is re-registered on every ctor call
    /// with fresh vars, so nested same-variant ctors (`Some(Some(6))`)
    /// clobbered each other's sig. MIR lowering reads
    /// `ExprKind::VariantCtor { adt_id, variant_idx }`, not this id, so a
    /// fresh id is safe.
    pub fn alloc_variant_ctor_fn_def_id(&mut self) -> FnDefId {
        let id = FnDefId::from_usize(self.next_ctor_fn_id);
        self.next_ctor_fn_id += 1;
        id
    }

    /// Register Fn Sig.
    pub fn register_fn_sig(&mut self, def_id: FnDefId, sig: FnSig) {
        self.fn_sigs.insert(def_id, sig);
    }

    /// Register whether a free function is declared `unsafe fn` (§3.5.30).
    /// Unregistered ids default to `false` in `is_unsafe_fn`.
    pub fn register_fn_unsafe(&mut self, def_id: FnDefId, is_unsafe: bool) {
        self.is_unsafe_fn.insert(def_id, is_unsafe);
    }

    /// Query whether a function is declared `unsafe fn`. Returns `false`
    /// for unregistered ids (safe-by-default). See `register_fn_unsafe`
    /// for the MVP population scope (free fns only).
    #[must_use]
    pub fn is_unsafe_fn(&self, def_id: FnDefId) -> bool {
        self.is_unsafe_fn.get(&def_id).copied().unwrap_or(false)
    }

    /// Replace the per-lint map (§3.5.30).
    pub fn set_lints(&mut self, lints: glyim_core::lint::LintMap) {
        self.lints = lints;
    }

    /// Look up the level for a lint. Missing entries default to `Warn`.
    #[must_use]
    pub fn lint_level(&self, id: glyim_core::lint::LintId) -> glyim_core::lint::LintLevel {
        self.lints
            .get(&id)
            .copied()
            .unwrap_or(glyim_core::lint::LintLevel::Warn)
    }

    /// Register the value type of a constant definition so `check_path` can
    /// resolve a `const` reference to a `thir::ExprKind::ConstRef` with the
    /// right type (plan: value-namespace const paths).
    pub fn register_const_ty(&mut self, def_id: ConstDefId, ty: Ty) {
        self.const_tys.insert(def_id, ty);
    }

    /// Register the value type of a `static` item so `check_path` can
    /// resolve a bare static path to `thir::ExprKind::StaticRef` with
    /// the right type. Mirrors `register_const_ty`.
    pub fn register_static_ty(&mut self, def_id: StaticDefId, ty: Ty) {
        self.static_tys.insert(def_id, ty);
    }

    /// Register whether the static is `static mut`.
    pub fn register_static_is_mut(&mut self, def_id: StaticDefId, is_mut: bool) {
        self.static_is_mut.insert(def_id, is_mut);
    }

    /// Register a trait definition (its name and method set) so that vtable
    /// generation and other downstream passes can resolve the trait's methods.
    pub fn register_trait_def(&mut self, id: glyim_core::def_id::TraitDefId, def: crate::TraitDef) {
        // Script 299: keep `trait_by_name` up to date for *user* traits too,
        // not just the builtins pre-registered by `register_builtin_ranges`.
        // Without this, a trait used through a path (e.g. `T: FromStr`) could
        // resolve to a different LocalDefId depending on the traversal order
        // (module scope walk vs. `pub use` re-export walk), producing two
        // `TraitDefId`s for the same logical trait. `resolve_path_to_trait_def_id`
        // now prefers `trait_by_name` so all lookups agree.
        //
        // User traits overwrite builtin entries of the same name — preserving
        // the "user-declared wins over builtin" preference that
        // `resolve_path_to_trait_def_id` documents.
        self.trait_by_name.insert(def.name, id);
        self.trait_defs.insert(id, def);
    }

    /// Register a concrete impl's associated-type definitions for projection
    /// resolution (plan unstub-5 P5). `self_ty` + `trait_def_id` key the entry;
    /// each `(assoc_name, defining_ty)` is the resolved `type X = ...;`.
    pub fn register_impl_assoc_types(
        &mut self,
        self_ty: Ty,
        trait_def_id: glyim_core::def_id::TraitDefId,
        assoc_types: Vec<(Name, Ty)>,
    ) {
        self.impl_assoc_types
            .insert((self_ty, trait_def_id), assoc_types);
    }

    /// Reverse-lookup variant of `resolve_associated_type` that finds the entry
    /// by `self_ty` + assoc name alone (no trait needed); used for concrete
    /// `Type::Item` paths (plan unstub-5 P5).
    ///
    /// Matching is by ADT identity (`AdtId`) when `self_ty` is an ADT, so that
    /// distinct `Ty` handles with the same underlying struct/enum (e.g.
    /// differing only in their `Substitution` index) still resolve. This is the
    /// correct semantics: an impl's associated type is keyed by the self type's
    /// ADT, not by a specific substitution.
    #[must_use]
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
            .and_then(|((_, _), entries)| {
                entries
                    .iter()
                    .find(|(name, _)| *name == assoc_name)
                    .map(|(_, ty)| *ty)
            })
    }

    /// Structural ADT-type equality with the arena: two `Ty`s that both denote
    /// the same `Adt(adt_id, _)` compare equal even when they are distinct arena
    /// allocations. Used to key associated-type lookups by logical type rather
    /// than by `Ty` handle (plan unstub-5 P5).
    /// Resolve an associated-type projection `Self::Item` / `Type::Item` to its
    /// defining type, given the concrete `self_ty` and the trait it's bound to.
    /// Returns `None` when no matching impl registration exists (the abstract /
    /// generic-param case, which requires the full trait solver).
    #[must_use]
    pub fn resolve_associated_type(
        &self,
        self_ty: Ty,
        trait_def_id: glyim_core::def_id::TraitDefId,
        assoc_name: Name,
    ) -> Option<Ty> {
        // Exact (self_ty, trait) key match. `Ty` equality is by interned raw
        // index; the frozen `TyCtx` (used by codegen) adds `by_adt` /
        // param-placeholder fallbacks, but the mutation phase only needs the
        // exact registration. A single registered entry is keyed here, so the
        // inner `find` can never be ambiguous — no first-match hazard.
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
        // By-ADT fallback: an impl's associated type is keyed by the self type's
        // ADT, not a specific `Ty` handle. When `self_ty` is a concrete
        // instantiation of a *generic* impl (e.g. `ReadyT<i32>` matching
        // `impl<T> Future for ReadyT<T>`), the exact key misses but the ADT
        // matches — resolve to the impl's associated type, which
        // `subst_ty`'s `impl_param_subst` then specializes (T := i32).
        let self_adt = match self.ty_kind(self_ty) {
            TyKind::Adt(id, _) => Some(*id),
            _ => None,
        };
        if let Some(adt) = self_adt {
            for ((sty, tid), entries) in &self.impl_assoc_types {
                if *tid != trait_def_id {
                    continue;
                }
                let matches = matches!(self.ty_kind(*sty), TyKind::Adt(b, _) if b == &adt)
                    && entries.iter().any(|(n, _)| *n == assoc_name);
                if matches {
                    return entries
                        .iter()
                        .find(|(name, _)| *name == assoc_name)
                        .map(|(_, ty)| *ty);
                }
            }
        }
        None
    }

    /// Build a substitution that replaces an impl's own generic parameters with
    /// the concrete type arguments carried by `concrete_self` (`new_self`).
    ///
    /// Example: for `impl<T> Future for Ready<T> { type Output = T }` the assoc
    /// type registers `Output = T` where `T` is the impl's parameter. When we
    /// normalize `Ready<i32>::Output`, `concrete_self` is `Ready<i32>`; this
    /// finds the impl's `Self` pattern `Ready<T>`, aligns `T` (position 0) with
    /// `i32` (position 0 of `Ready<i32>`), and returns `{ T.index -> i32 }`. The
    /// caller applies it so the normalized type becomes `i32` rather than the
    /// dangling `T`.
    pub(crate) fn impl_param_subst(
        &self,
        concrete_self: Ty,
        trait_def_id: glyim_core::def_id::TraitDefId,
        _assoc_name: Name,
    ) -> rustc_hash::FxHashMap<u32, GenericArg> {
        let mut map = rustc_hash::FxHashMap::default();
        let concrete_args: Vec<GenericArg> = match self.ty_kind(concrete_self) {
            TyKind::Adt(_, substs) => self.substitution_args(*substs).to_vec(),
            TyKind::Tuple(substs) => self.substitution_args(*substs).to_vec(),
            _ => return map,
        };
        // Find the impl registered for this trait whose `Self` ADT matches.
        for (impl_self, tid) in self.impl_assoc_types.keys() {
            if *tid != trait_def_id {
                continue;
            }
            let impl_args: Option<Vec<GenericArg>> = match self.ty_kind(*impl_self) {
                TyKind::Adt(_, substs) => Some(self.substitution_args(*substs).to_vec()),
                TyKind::Tuple(substs) => Some(self.substitution_args(*substs).to_vec()),
                _ => None,
            };
            let Some(impl_args) = impl_args else { continue };
            // ADT identity already established by the trait key + substs match
            // below; require the same arity then align param positions.
            if impl_args.len() != concrete_args.len() {
                continue;
            }
            let mut matched = true;
            for (ia, ca) in impl_args.iter().zip(concrete_args.iter()) {
                match ia {
                    GenericArg::Ty(it) if matches!(self.ty_kind(*it), TyKind::Param(_)) => {
                        if let TyKind::Param(p) = self.ty_kind(*it) {
                            map.insert(p.index, ca.clone());
                        }
                    }
                    _ => {
                        // Non-param impl arg (e.g. concrete) must match the
                        // concrete argument positionally; otherwise this impl is
                        // not the one we want.
                        if ia != ca {
                            matched = false;
                            break;
                        }
                    }
                }
            }
            if matched {
                return map;
            }
        }
        map
    }

    /// Query the traits a generic parameter (by name) is bound to. Populated
    /// during `typeck_crate` from `generic_params` / `where_clauses` (plan
    /// unstub-5 P5). Used for associated-type projection and method dispatch
    /// on a generic receiver.
    #[must_use]
    pub fn param_bounds_for(
        &self,
        name: Name,
    ) -> Option<&[(Name, glyim_core::def_id::TraitDefId)]> {
        self.param_bounds.get(&name).map(std::vec::Vec::as_slice)
    }

    /// Register a parenthesized `Fn`-trait bound signature for a type param.
    pub fn register_fn_trait_sig(&mut self, param_name: Name, sig: crate::FnSig) {
        self.fn_trait_sigs.insert(param_name, sig);
    }

    /// Look up the registered `Fn`/`FnMut`/`FnOnce` bound signature for a
    /// type param (used to type `f()` on `F: FnOnce(..) -> R`).
    #[must_use]
    pub fn fn_trait_sig_for(&self, param_name: Name) -> Option<&crate::FnSig> {
        self.fn_trait_sigs.get(&param_name)
    }

    /// Find a registered trait definition that declares an associated type
    /// with the given name. Used to resolve `Self::Item` to a projection
    /// against the enclosing trait (plan unstub-5 P5). Returns the first match.
    #[must_use]
    pub fn find_trait_with_assoc_type(
        &self,
        assoc_name: Name,
    ) -> Option<glyim_core::def_id::TraitDefId> {
        self.trait_defs
            .iter()
            .find(|(_, def)| def.associated_types.contains(&assoc_name))
            .map(|(id, _)| *id)
    }

    /// Get the trait definition by ID (read-only view into the type context).
    #[must_use]
    pub fn trait_def(&self, id: glyim_core::def_id::TraitDefId) -> Option<&crate::TraitDef> {
        self.trait_defs.get(&id)
    }

    /// `fn_sig`.
    #[must_use]
    pub fn fn_sig(&self, def_id: FnDefId) -> Option<&FnSig> {
        self.fn_sigs.get(&def_id)
    }

    /// Every registered function id. Used by `glyim-typeck::zonk::zonk_fn_sigs`
    /// to fold inference variables out of builtin-method signatures that were
    /// *re-registered* during body checking with unresolved `Infer` args.
    #[must_use]
    pub fn fn_sig_ids(&self) -> Vec<FnDefId> {
        self.fn_sigs.keys().copied().collect()
    }

    /// Value type of a constant definition (mirrors `fn_sig` for consts).
    #[must_use]
    pub fn const_ty(&self, def_id: ConstDefId) -> Option<Ty> {
        self.const_tys.get(&def_id).copied()
    }

    /// The value type of a static item. Mirrors `const_ty`.
    #[must_use]
    pub fn static_ty(&self, def_id: StaticDefId) -> Option<Ty> {
        self.static_tys.get(&def_id).copied()
    }

    #[must_use]
    /// Static Is Mut.
    pub fn static_is_mut(&self, def_id: StaticDefId) -> bool {
        self.static_is_mut.get(&def_id).copied().unwrap_or(false)
    }

    /// Every registered closure id. Used by post-inference passes
    /// (`glyim-typeck::zonk::zonk_closure_sigs`) that must fold inference
    /// variables out of the closure signatures registered during body
    /// checking — those signatures capture the closure body's result type
    /// as it was at *registration* time (often a raw `Infer(Int(_))`),
    /// which codegen then cannot lower.
    #[must_use]
    pub fn closure_sig_ids(&self) -> Vec<ClosureId> {
        self.closure_sigs.keys().copied().collect()
    }

    /// `register_closure_sig`.
    pub fn register_closure_sig(&mut self, closure_id: ClosureId, sig: FnSig) {
        self.closure_sigs.insert(closure_id, sig);
    }

    /// `closure_sig`.
    #[must_use]
    pub fn closure_sig(&self, closure_id: ClosureId) -> Option<&FnSig> {
        self.closure_sigs.get(&closure_id)
    }

    /// Recover the synthetic `AdtId` representing a closure's captured
    /// environment. Used by the DWARF debug-info pass to emit real per-capture
    /// member types for a `TyKind::Closure` value.
    #[must_use]
    pub fn closure_adt(&self, closure_id: ClosureId) -> Option<AdtId> {
        self.closure_adt_map.get(&closure_id).copied()
    }

    /// `register_body_ty`.
    pub fn register_body_ty(&mut self, def_id: LocalDefId, ty: Ty) {
        self.body_tys.insert(def_id, ty);
    }

    /// `body_ty`.
    #[must_use]
    pub fn body_ty(&self, def_id: LocalDefId) -> Option<Ty> {
        self.body_tys.get(&def_id).copied()
    }

    /// freeze.
    #[must_use]
    pub fn freeze(&self) -> super::ty_ctx::TyCtx {
        super::ty_ctx::TyCtx {
            arena: std::sync::Arc::clone(&self.arena),
            regions: self.regions.clone(),
            resolver: self.resolver.clone(),
            auto_trait_registry: self.auto_trait_registry.clone(),
            deref_registry: self.deref_registry.clone(),
            adt_reprs: self.adt_reprs.clone(),
            opaque_hidden: self.opaque_hidden.clone(),
            interior_mutable_adt_ids: self.interior_mutable_adt_ids.clone(),
            adt_defs: self.adt_defs.clone(),
            adt_by_name: self.adt_by_name.clone(),
            trait_defs: self.trait_defs.clone(),
            trait_by_name: self.trait_by_name.clone(),
            variant_types: self.variant_types.clone(),
            fn_sigs: self.fn_sigs.clone(),
            const_tys: self.const_tys.clone(),
            static_tys: self.static_tys.clone(),
            static_is_mut: self.static_is_mut.clone(),
            closure_sigs: self.closure_sigs.clone(),
            closure_adt_map: self.closure_adt_map.clone(),
            impl_assoc_types: self.impl_assoc_types.clone(),
            body_tys: self.body_tys.clone(),
            lang_items: self.lang_items.clone(),
            drop_impls: self.drop_impls.clone(),
            impl_method_fns: self.impl_method_fns.clone(),
            extern_fns: self.extern_fns.clone(),
            const_fns: self.const_fns.clone(),
            inherent_method_fns: self.inherent_method_fns.clone(),
            inherent_methods_by_name: self.inherent_methods_by_name.clone(),
            builtin_fn_index: {
                let mut m: rustc_hash::FxHashMap<FnDefId, (AdtId, Name)> =
                    rustc_hash::FxHashMap::default();
                for ((adt, name), (fn_id, _)) in &self.builtin_method_fns {
                    m.insert(*fn_id, (*adt, *name));
                }
                for ((_recv, name), (fn_id, _)) in &self.primitive_method_fns {
                    m.insert(*fn_id, (AdtId::from_usize(0), *name));
                }
                m
            },
        }
    }

    /// `freeze_owned`.
    #[must_use]
    pub fn freeze_owned(self) -> super::ty_ctx::TyCtx {
        super::ty_ctx::TyCtx {
            arena: self.arena,
            regions: self.regions,
            resolver: self.resolver,
            auto_trait_registry: self.auto_trait_registry,
            deref_registry: self.deref_registry,
            adt_reprs: self.adt_reprs,
            opaque_hidden: self.opaque_hidden,
            interior_mutable_adt_ids: self.interior_mutable_adt_ids,
            adt_defs: self.adt_defs,
            adt_by_name: self.adt_by_name,
            trait_defs: self.trait_defs.clone(),
            trait_by_name: self.trait_by_name.clone(),
            variant_types: self.variant_types,
            fn_sigs: self.fn_sigs,
            const_tys: self.const_tys,
            static_tys: self.static_tys,
            static_is_mut: self.static_is_mut,
            closure_sigs: self.closure_sigs,
            closure_adt_map: self.closure_adt_map,
            impl_assoc_types: self.impl_assoc_types,
            body_tys: self.body_tys,
            lang_items: self.lang_items,
            drop_impls: self.drop_impls,
            impl_method_fns: self.impl_method_fns,
            extern_fns: self.extern_fns.clone(),
            const_fns: self.const_fns.clone(),
            inherent_method_fns: self.inherent_method_fns.clone(),
            inherent_methods_by_name: self.inherent_methods_by_name.clone(),
            builtin_fn_index: {
                let mut m: rustc_hash::FxHashMap<FnDefId, (AdtId, Name)> =
                    rustc_hash::FxHashMap::default();
                for ((adt, name), (fn_id, _)) in &self.builtin_method_fns {
                    m.insert(*fn_id, (*adt, *name));
                }
                for ((_recv, name), (fn_id, _)) in &self.primitive_method_fns {
                    m.insert(*fn_id, (AdtId::from_usize(0), *name));
                }
                m
            },
        }
    }

    /// Mutable access to the language-item registry (builtin `Option`/`Range`/`Drop`/…).
    pub fn lang_items_mut(&mut self) -> &mut LangItems {
        &mut self.lang_items
    }

    /// `mark_adt_interior_mutable`.
    pub fn mark_adt_interior_mutable(&mut self, adt_id: AdtId) {
        self.interior_mutable_adt_ids.insert(adt_id);
        self.interior_mutability_cache.insert(adt_id, true);
    }

    /// Record the concrete hidden type for an opaque type (`impl Trait` /
    /// `type X = impl Trait` position) at its defining use. Consulted by
    /// auto-trait computation (§7.2) so an opaque type delegates its auto-trait
    /// set to its underlying concrete type instead of being assumed to have
    /// none.
    pub fn register_opaque_hidden(&mut self, opaque_id: OpaqueTyId, hidden: Ty) {
        self.opaque_hidden.insert(opaque_id, hidden);
    }

    /// Record that `adt_id` has an explicit `Drop` impl (or is an owning
    /// builtin such as `String`/`Vec`/`Box`). Consulted by the unified
    /// `TyCtx::needs_drop`; this is the single place drop-carrying-ness is
    /// declared, replacing the previously-divergent per-crate guesses.
    pub fn mark_has_drop(&mut self, adt_id: AdtId) {
        self.drop_impls.insert(adt_id);
    }

    /// Register that `impl trait_def_id for <adt_id>` provides `method_name`
    /// via the function `fn_def_id`. Populated during `typeck_crate` from
    /// `impl Trait for Type` items; carried into the frozen `TyCtx` for
    /// monomorphization / interpreter devirtualization.
    /// T179-PATCHED [TCK-29]: mirror of `TyCtx::resolve_trait_method` on the
    /// mutable context. `impl_method_fns` is populated by typeck's impl scan,
    /// which runs on `TyCtxMut`. The universal method gate in `check_expr`
    /// needs this lookup while only holding a `TyCtxMut`.
    #[must_use]
    pub fn resolve_trait_method(
        &self,
        trait_def_id: glyim_core::def_id::TraitDefId,
        recv_ty: crate::Ty,
        method_name: Name,
    ) -> Option<FnDefId> {
        // Peel leading references so `&T` / `&mut T` receivers see the
        // underlying `Self` (mirrors the frozen-context implementation).
        let mut base = recv_ty;
        while let crate::TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        let candidates = [base, recv_ty];
        for cand in candidates {
            if let Some(methods) = self.impl_method_fns.get(&(trait_def_id, cand))
                && let Some(&fn_id) = methods.get(&method_name)
            {
                return Some(fn_id);
            }
        }
        None
    }

    /// Resolve `Ty::method` without knowing the trait (e.g.
    /// `i32::default()`); mirror of the frozen-context lookup.
    #[must_use]
    pub fn trait_method_by_self_ty(&self, ty: crate::Ty, method_name: Name) -> Option<FnDefId> {
        let mut base = ty;
        while let crate::TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        for cand in [base, ty] {
            for ((_, self_ty), methods) in &self.impl_method_fns {
                if *self_ty == cand
                    && let Some(&fn_id) = methods.get(&method_name)
                {
                    return Some(fn_id);
                }
            }
        }
        None
    }

    /// Mirror of `TyCtx::implements_trait` on the mutable context (the
    /// solver's unsizing gate runs here while impls are being registered):
    /// whether any `impl trait_def_id for <concrete>` entry exists for the
    /// `Self` / `&Self` / `&mut Self` key shapes.
    #[must_use]
    pub fn implements_trait(
        &self,
        trait_def_id: glyim_core::def_id::TraitDefId,
        concrete_ty: Ty,
    ) -> bool {
        let mut base = concrete_ty;
        while let crate::TyKind::Ref(_, inner, _) = self.ty_kind(base) {
            base = *inner;
        }
        let candidates = [base, concrete_ty];
        candidates
            .iter()
            .any(|c| self.impl_method_fns.contains_key(&(trait_def_id, *c)))
    }

    /// Register Impl Method.
    pub fn register_impl_method(
        &mut self,
        trait_def_id: glyim_core::def_id::TraitDefId,
        self_ty: Ty,
        method_name: Name,
        fn_def_id: FnDefId,
    ) {
        self.impl_method_fns
            .entry((trait_def_id, self_ty))
            .or_default()
            .insert(method_name, fn_def_id);
    }

    fn compute_adt_interior_mutability(&mut self, adt_id: AdtId) -> bool {
        if let Some(&cached) = self.interior_mutability_cache.get(&adt_id) {
            return cached;
        }
        if self.interior_mutable_adt_ids.contains(&adt_id) {
            self.interior_mutability_cache.insert(adt_id, true);
            return true;
        }
        let def = if let Some(def) = self.adt_defs.get(&adt_id) {
            def.clone()
        } else {
            self.interior_mutability_cache.insert(adt_id, false);
            return false;
        };
        let result = self.compute_adt_interior_mutability_with_def(adt_id, &def);
        self.interior_mutability_cache.insert(adt_id, result);
        result
    }

    fn compute_adt_interior_mutability_with_def(&mut self, adt_id: AdtId, def: &AdtDef) -> bool {
        let mut visiting = FxHashSet::default();
        self.compute_adt_interior_mutability_rec(adt_id, def, &mut visiting)
    }

    fn compute_adt_interior_mutability_rec(
        &mut self,
        adt_id: AdtId,
        def: &AdtDef,
        visiting: &mut FxHashSet<AdtId>,
    ) -> bool {
        if visiting.contains(&adt_id) {
            // Already on the recursion stack: an infinitely-sized type
            // (`struct Node { next: Node }`) or a mutually-recursive pair
            // (`struct A { b: B }` / `struct B { a: A }`). Break the cycle.
            // The result is irrelevant — layout will reject the type as
            // `LayoutError::Cycle` — but we must not recurse further.
            return false;
        }
        visiting.insert(adt_id);
        for field in def.fields.iter() {
            let field_ty = field.ty;
            let flags = self.ty_flags(field_ty);
            if flags.contains(TypeFlags::HAS_INTERIOR_MUTABILITY) {
                visiting.remove(&adt_id);
                return true;
            }
            if let TyKind::Adt(child_adt_id, _) = self.ty_kind(field_ty) {
                // Descend through the SAME `visiting` set. The previous code
                // called `self.compute_adt_interior_mutability(child)`, which
                // allocates a fresh `FxHashSet` — so the guard only covered a
                // single ADT's own fields and the recursion looped forever on
                // any cyclic type (`struct Node { next: Node }` overflowed the
                // host stack, which is an uncatchable abort).
                let child_id = *child_adt_id;
                let child_def = match self.adt_defs.get(&child_id) {
                    Some(d) => d.clone(),
                    None => continue,
                };
                if self.compute_adt_interior_mutability_rec(child_id, &child_def, visiting) {
                    visiting.remove(&adt_id);
                    return true;
                }
            }
        }
        visiting.remove(&adt_id);
        false
    }

    /// Register built-in range types as ADTs.
    pub fn register_builtin_ranges(&mut self) {
        use crate::adt_def::{AdtDef, AdtKind, FieldDef, VariantDef};
        use glyim_core::arena::IndexVec;
        use glyim_core::def_id::AdtId;

        // Builtin ADTs live in the implicit builtin/core crate (krate 0). Map a
        // local id to its `DefId` for the lang-item registry.
        let def_id =
            |n: u32| DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(n as usize));

        // Helper to create a struct AdtDef with given field types.
        // This is a plain function, not a closure, so it doesn't capture self.
        // But we can't define a nested function that uses self.resolver directly.
        // We'll just create each def manually.

        // Create a type variable for T.
        let t_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: self.resolver.intern("T"),
        }));

        // Helper to make field defs for a list of types.
        // We'll call self.resolver.intern directly inside the loop.
        // This is safe because we don't hold any borrows across calls.
        let make_field_defs = |fields: Vec<Ty>, this: &mut Self| {
            let mut field_defs = IndexVec::new();
            for (i, ty) in fields.iter().enumerate() {
                field_defs.push(FieldDef {
                    name: this.resolver.intern(&format!("field_{i}")),
                    ty: *ty,
                });
            }
            field_defs
        };

        // Helper to make a struct AdtDef.
        let make_struct_def = |fields: Vec<Ty>, this: &mut Self| {
            let field_defs = make_field_defs(fields, this);
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: this.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };

        // Register Range<T> (start, end) - ID 1000
        let def = make_struct_def(vec![t_var, t_var], self);
        self.register_adt(AdtId::from_usize(1000), def);
        let _ = self.lang_items.register(LangItem::Range, def_id(1000));

        // Register RangeInclusive<T> (start, end) - ID 1001
        let def = make_struct_def(vec![t_var, t_var], self);
        self.register_adt(AdtId::from_usize(1001), def);
        let _ = self
            .lang_items
            .register(LangItem::RangeInclusive, def_id(1001));

        // Register RangeFrom<T> (start) - ID 1002
        let def = make_struct_def(vec![t_var], self);
        self.register_adt(AdtId::from_usize(1002), def);
        let _ = self.lang_items.register(LangItem::RangeFrom, def_id(1002));

        // Register RangeTo<T> (end) - ID 1003
        let def = make_struct_def(vec![t_var], self);
        self.register_adt(AdtId::from_usize(1003), def);
        let _ = self.lang_items.register(LangItem::RangeTo, def_id(1003));

        // Register RangeToInclusive<T> (end) - ID 1004
        let def = make_struct_def(vec![t_var], self);
        self.register_adt(AdtId::from_usize(1004), def);
        let _ = self
            .lang_items
            .register(LangItem::RangeToInclusive, def_id(1004));

        // Register UnsafeCell<T> - ID 1005
        // This is a special ADT for interior mutability.
        let unsafe_cell_t_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: self.resolver.intern("T"),
        }));
        let unsafe_cell_def = {
            let mut field_defs = IndexVec::new();
            // UnsafeCell has a single field: value of type T.
            field_defs.push(FieldDef {
                name: self.resolver.intern("value"),
                ty: unsafe_cell_t_var,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: self.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        self.register_adt(AdtId::from_usize(1005), unsafe_cell_def);
        let _ = self
            .lang_items
            .register(LangItem::UnsafeCellAdt, def_id(1005));
        // Mark it as interior mutable.
        self.mark_adt_interior_mutable(AdtId::from_usize(1005));

        // Register Option<T> - ID 1010
        // A two-variant enum: `None` (no fields) and `Some(T)`.
        let none_fields = IndexVec::new();
        let mut some_fields = IndexVec::new();
        some_fields.push(FieldDef {
            name: self.resolver.intern("0"),
            ty: t_var,
        });
        let option_def = AdtDef {
            kind: AdtKind::Enum,
            fields: IndexVec::new(),
            variants: vec![
                VariantDef {
                    name: self.resolver.intern("None"),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: none_fields,
                },
                VariantDef {
                    name: self.resolver.intern("Some"),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: some_fields.clone(),
                },
            ],
            generic_params: vec![self.resolver.intern("T")],
        };
        self.register_adt(AdtId::from_usize(1010), option_def.clone());
        let _ = self.lang_items.register(LangItem::Option, def_id(1010));
        // Register `Option` by name so the path type `Option<T>` resolves from
        // user code (the lang-item registration alone only ties it to the
        // `Option` lang item, not the name used in type position).
        self.register_adt_with_name(
            self.resolver.intern("Option"),
            AdtId::from_usize(1010),
            option_def,
        );

        // Register `Vec<T>` - ID 1020.
        // An owning collection. Its registered `AdtDef` must mirror the
        // real on-stack layout, because codegen reads/writes the vector
        // header by *word offset* (`glyim_vec_push` writes ptr/cap/len at
        // bytes 0/8/16; the `len` builtin extracts word 2). The stdlib
        // `Vec<T>` is `{ buf: RawVec<T>, len: usize }` where `RawVec<T>`
        // is `{ ptr: *mut T, cap: usize }` — i.e. three words:
        //
        //     [ buf.ptr: *mut T ][ buf.cap: usize ][ len: usize ]
        //
        // Modelling this as a single `buf: T` field (as it was before)
        // gave `Vec<i32>` a 4-byte layout and made `len` read word 2 of a
        // 1-word array — an `ExtractOutOfRange`. No struct literal ever
        // constructs `Vec`, so the field *types* only matter for layout;
        // the pointer/`usize` triple produces exactly the 24-byte
        // align-8 layout codegen assumes.
        let vec_t_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: self.resolver.intern("T"),
        }));
        let usize_ty = self.mk_ty(TyKind::Uint(UintTy::Usize));
        let mut vec_field_defs = IndexVec::new();
        vec_field_defs.push(FieldDef {
            name: self.resolver.intern("buf_ptr"),
            ty: self.mk_ty(TyKind::RawPtr(vec_t_var, Mutability::Mut)),
        });
        vec_field_defs.push(FieldDef {
            name: self.resolver.intern("buf_cap"),
            ty: usize_ty,
        });
        vec_field_defs.push(FieldDef {
            name: self.resolver.intern("len"),
            ty: usize_ty,
        });
        let vec_def = AdtDef {
            kind: AdtKind::Struct,
            fields: vec_field_defs.clone(),
            variants: vec![VariantDef {
                name: self.resolver.intern(""),
                style: crate::adt_def::VariantStyle::Unit,
                fields: vec_field_defs,
            }],
            generic_params: vec![self.resolver.intern("T")],
        };
        self.register_adt(AdtId::from_usize(1020), vec_def.clone());
        let _ = self.lang_items.register(LangItem::Vec, def_id(1020));
        self.register_adt_with_name(
            self.resolver.intern("Vec"),
            AdtId::from_usize(1020),
            vec_def,
        );
        // `Vec` is an owning builtin (it owns a heap buffer) — record that it
        // carries a `Drop` impl so `needs_drop` is correct (see `mark_has_drop`).
        self.mark_has_drop(AdtId::from_usize(1020));

        // Register `PhantomData<T>` - ID 1030.
        // A zero-sized marker type. Only its name + arity matter for resolution.
        let pd_t_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: self.resolver.intern("T"),
        }));
        let mut pd_field_defs = IndexVec::new();
        pd_field_defs.push(FieldDef {
            name: self.resolver.intern("marker"),
            ty: pd_t_var,
        });
        let pd_def = AdtDef {
            kind: AdtKind::Struct,
            fields: pd_field_defs.clone(),
            variants: vec![VariantDef {
                name: self.resolver.intern(""),
                style: crate::adt_def::VariantStyle::Unit,
                fields: pd_field_defs,
            }],
            generic_params: vec![self.resolver.intern("T")],
        };
        self.register_adt(AdtId::from_usize(1030), pd_def.clone());
        let _ = self
            .lang_items
            .register(LangItem::PhantomDataAdt, def_id(1030));
        self.register_adt_with_name(
            self.resolver.intern("PhantomData"),
            AdtId::from_usize(1030),
            pd_def,
        );

        // Register `Result<T, E>` - ID 1011.
        // The two-variant enum `Ok(T)` / `Err(E)`. Used pervasively by std
        // (e.g. `io::Result<T> = Result<T, io::Error>`). Generic arity 2.
        let mut ok_fields = IndexVec::new();
        ok_fields.push(FieldDef {
            name: self.resolver.intern("0"),
            ty: t_var,
        });
        // `E` — the error type parameter (`Param(1)`). `t_var` above is
        // `Param(0)` (`T`); the `Err` variant needs its own parameter.
        let e_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 1,
            name: self.resolver.intern("E"),
        }));
        let mut err_fields = IndexVec::new();
        err_fields.push(FieldDef {
            name: self.resolver.intern("0"),
            // `Err(E)` — field type is `Param(1)` (`E`), NOT `Param(0)` (`T`).
            // Typing it `t_var` bound `Result::Err(e)` patterns to `T`
            // (`Result<usize, Error>::Err(e)` gave `e: usize`), which then
            // cascaded into `e.kind()` being "no method `kind` on usize" and
            // dozens of downstream errors across the stdlib error-handling
            // paths.
            ty: e_var,
        });
        let result_def = AdtDef {
            kind: AdtKind::Enum,
            fields: IndexVec::new(),
            variants: vec![
                VariantDef {
                    name: self.resolver.intern("Ok"),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: ok_fields,
                },
                VariantDef {
                    name: self.resolver.intern("Err"),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: err_fields,
                },
            ],
            generic_params: vec![self.resolver.intern("T"), self.resolver.intern("E")],
        };
        self.register_adt(AdtId::from_usize(1011), result_def.clone());
        self.register_adt_with_name(
            self.resolver.intern("Result"),
            AdtId::from_usize(1011),
            result_def,
        );
        let _ = self.lang_items.register(LangItem::Result, def_id(1011));

        // Register `Ordering` (memory-order enum) - ID 1015.
        // The core library's `cmp.g` declares comparison `Ordering`
        // (`Less`/`Equal`/`Greater`); the stdlib's atomics (`sync.g`) reuse
        // the name for memory orderings (`Acquire`/`Release`/`Relaxed`/
        // `SeqCst`). Register a single enum carrying all seven variants so
        // both sets of paths (`Ordering::Acquire`, `Ordering::Less`, …)
        // resolve against one canonical ADT.
        let ordering_unit = |this: &mut Self, name: &str| VariantDef {
            name: this.resolver.intern(name),
            style: crate::adt_def::VariantStyle::Unit,
            fields: IndexVec::new(),
        };
        let ordering_def = AdtDef {
            kind: AdtKind::Enum,
            fields: IndexVec::new(),
            variants: vec![
                ordering_unit(self, "Less"),
                ordering_unit(self, "Equal"),
                ordering_unit(self, "Greater"),
                ordering_unit(self, "Acquire"),
                ordering_unit(self, "Release"),
                ordering_unit(self, "Relaxed"),
                ordering_unit(self, "SeqCst"),
            ],
            generic_params: Vec::new(),
        };
        self.register_adt(AdtId::from_usize(1015), ordering_def.clone());
        let _ = self.lang_items.register(LangItem::Ordering, def_id(1015));
        self.register_adt_with_name(
            self.resolver.intern("Ordering"),
            AdtId::from_usize(1015),
            ordering_def,
        );

        // Register `AtomicBool` (1016), `AtomicUsize` (1017), `AtomicU8`
        // (1018) as unit-struct builtins. Their methods (`load`/`store`/
        // `fetch_add`/`fetch_sub`/`compare_exchange`) live in the builtin
        // method table below, keyed on these ids.
        // ATOMICS-LAYOUT: `AtomicBool`/`AtomicUsize`/`AtomicU8`/`AtomicI32`/
        // `AtomicU32` are declared in `sync.g` as `struct AtomicX { v:
        // UnsafeCell<T> }`, so each is exactly one `T` wide (`UnsafeCell<T>`
        // is `repr(transparent)`). They used to be registered here with
        // *zero* fields — a 0-byte LLVM type — so `AtomicBool::new(true)`
        // stored `const_zero()` into a zero-byte alloca and silently
        // discarded the value, and every `load` read nothing. The field
        // type is the bare integer (`u8`/`usize`/…), which has the same
        // size and alignment as the `UnsafeCell<T>` wrapper it stands in
        // for. The builtin method table resolves the atomic methods, so
        // `sync.g`'s own impl bodies (which would access `.v`) are never
        // reached; only the layout matters here.
        let atomic_struct = |this: &mut Self, name: &str, id: AdtId, field_ty: Ty| {
            let mut fields = IndexVec::new();
            fields.push(FieldDef {
                name: this.resolver.intern("v"),
                ty: field_ty,
            });
            let def = AdtDef {
                kind: AdtKind::Struct,
                fields: fields.clone(),
                variants: vec![VariantDef {
                    name: this.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields,
                }],
                generic_params: Vec::new(),
            };
            this.register_adt(id, def.clone());
            this.register_adt_with_name(this.resolver.intern(name), id, def);
        };
        let ab_u8 = self.mk_ty(TyKind::Uint(UintTy::U8));
        let ab_usize = self.mk_ty(TyKind::Uint(UintTy::Usize));
        let ab_i32 = self.mk_ty(TyKind::Int(IntTy::I32));
        let ab_u32 = self.mk_ty(TyKind::Uint(UintTy::U32));
        atomic_struct(self, "AtomicBool", AdtId::from_usize(1016), ab_u8);
        atomic_struct(self, "AtomicUsize", AdtId::from_usize(1017), ab_usize);
        atomic_struct(self, "AtomicU8", AdtId::from_usize(1018), ab_u8);
        atomic_struct(self, "AtomicI32", AdtId::from_usize(1019), ab_i32);
        atomic_struct(self, "AtomicU32", AdtId::from_usize(1021), ab_u32);
        // `ExitStatus` (1022) — a unit struct carrying a `code` field for the
        // stdlib's `Child::wait` result. Register with one `i32`-typed field.
        let i32_ty = self.mk_ty(TyKind::Int(IntTy::I32));
        let mut exit_fields = IndexVec::new();
        exit_fields.push(FieldDef {
            name: self.resolver.intern("code"),
            ty: i32_ty,
        });
        let exit_status_def = AdtDef {
            kind: AdtKind::Struct,
            fields: exit_fields.clone(),
            variants: vec![VariantDef {
                name: self.resolver.intern(""),
                style: crate::adt_def::VariantStyle::Unit,
                fields: exit_fields,
            }],
            generic_params: Vec::new(),
        };
        self.register_adt(AdtId::from_usize(1022), exit_status_def.clone());
        let _ = self.lang_items.register(LangItem::ExitStatus, def_id(1022));
        self.register_adt_with_name(
            self.resolver.intern("ExitStatus"),
            AdtId::from_usize(1022),
            exit_status_def,
        );

        // Register `UnsafeCell<T>` by name (already registered at 1005 above,
        // but `register_adt` alone does not make it name-resolvable in type
        // position).
        self.register_adt_with_name(
            self.resolver.intern("UnsafeCell"),
            AdtId::from_usize(1005),
            AdtDef {
                kind: AdtKind::Struct,
                fields: IndexVec::new(),
                variants: vec![VariantDef {
                    name: self.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: IndexVec::new(),
                }],
                generic_params: vec![self.resolver.intern("T")],
            },
        );

        // Register `Box<T>` - ID 1040.
        // An owning pointer: the single `ptr` field is a real `*mut T`, so
        // layout gives `Box<T>` pointer size and a recursive type such as
        // `struct N { next: Option<Box<N>> }` is finite.
        let box_t_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: self.resolver.intern("T"),
        }));
        let box_ptr_ty = self.mk_ty(TyKind::RawPtr(box_t_var, Mutability::Mut));
        let mut box_field_defs = IndexVec::new();
        box_field_defs.push(FieldDef {
            name: self.resolver.intern("ptr"),
            ty: box_ptr_ty,
        });
        let box_def = AdtDef {
            kind: AdtKind::Struct,
            fields: box_field_defs.clone(),
            variants: vec![VariantDef {
                name: self.resolver.intern(""),
                style: crate::adt_def::VariantStyle::Unit,
                fields: box_field_defs,
            }],
            generic_params: vec![self.resolver.intern("T")],
        };
        self.register_adt(AdtId::from_usize(1040), box_def.clone());
        let _ = self.lang_items.register(LangItem::BoxAdt, def_id(1040));
        self.register_adt_with_name(
            self.resolver.intern("Box"),
            AdtId::from_usize(1040),
            box_def,
        );
        self.mark_has_drop(AdtId::from_usize(1040));

        // Register `String` as a builtin ADT (id 1050). The stdlib's
        // `string.g` declares `struct String { inner: Vec<u8> }` with ZERO
        // generic params — matching the real-world `String`. The earlier
        // registration used a single generic `T` placeholder, so when a
        // user-declared `struct String` was canonicalized to this AdtId the
        // generic-arity mismatch triggered "mismatched type argument counts"
        // (1-arg builtin String vs 0-arg user String) during unification.
        // Register it with 0 params so both agree.
        //
        // Its registered field list must mirror the real on-stack layout,
        // exactly like `Vec<T>` above: `{ ptr, cap, len }` = three words.
        // Codegen reads and writes the header by word offset (the
        // `glyim_string_push_str` runtime helper writes ptr/cap/len at
        // bytes 0/8/16, and the `len` builtin reads word 2). An empty field
        // list gave `String` a zero-byte layout, so without `--with-stdlib`
        // the LLVM backend allocated a 1-byte placeholder for the local and
        // `push_str` corrupted the stack (SIGBUS/SIGSEGV).
        let string_usize_ty = self.mk_ty(TyKind::Uint(UintTy::Usize));
        let string_buf_ptr_ty = {
            let u8_ty = self.mk_ty(TyKind::Uint(UintTy::U8));
            self.mk_ty(TyKind::RawPtr(u8_ty, Mutability::Mut))
        };
        let mut string_field_defs = IndexVec::new();
        string_field_defs.push(FieldDef {
            name: self.resolver.intern("buf_ptr"),
            ty: string_buf_ptr_ty,
        });
        string_field_defs.push(FieldDef {
            name: self.resolver.intern("buf_cap"),
            ty: string_usize_ty,
        });
        string_field_defs.push(FieldDef {
            name: self.resolver.intern("len"),
            ty: string_usize_ty,
        });
        let string_def = AdtDef {
            kind: AdtKind::Struct,
            fields: string_field_defs.clone(),
            variants: vec![VariantDef {
                name: self.resolver.intern(""),
                style: crate::adt_def::VariantStyle::Unit,
                fields: string_field_defs,
            }],
            generic_params: Vec::new(),
        };
        self.register_adt(AdtId::from_usize(1050), string_def.clone());
        let _ = self.lang_items.register(LangItem::StringAdt, def_id(1050));
        self.register_adt_with_name(
            self.resolver.intern("String"),
            AdtId::from_usize(1050),
            string_def,
        );
        self.mark_has_drop(AdtId::from_usize(1050));

        // stdlib fixed-id ADTs (`Error`, `ErrorKind`, `BufReader`,
        // `BufWriter`). Pass 1 and Pass 2 (in `glyim-typeck`) overwrite these
        // placeholders with the real struct/enum bodies from `io.g` at the
        // same ids.
        {
            let placeholder_struct = |this: &mut Self, name: &str, id: AdtId| {
                let def = AdtDef {
                    kind: AdtKind::Struct,
                    fields: IndexVec::new(),
                    variants: Vec::new(),
                    generic_params: Vec::new(),
                };
                this.register_adt(id, def.clone());
                this.register_adt_with_name(this.resolver.intern(name), id, def);
            };
            placeholder_struct(self, "Error", AdtId::from_usize(1070));
            placeholder_struct(self, "ErrorKind", AdtId::from_usize(1071));
            placeholder_struct(self, "BufReader", AdtId::from_usize(1072));
            placeholder_struct(self, "BufWriter", AdtId::from_usize(1073));
        }

        // Populate the builtin inherent-method table (Vec/String/Result/Option
        // methods the stdlib calls but which have no user `impl` block).
        // Script 137: register by name the builtin ADTs that lacked a name
        // mapping. `adt_id_by_name` is used by use-site ADT resolution
        // (resolve_name_to_adt_ty, Script 127) to prefer the canonical
        // builtin AdtId over the def-map's id. Without these name
        // registrations, `Result`/`String`/`Box`/`PhantomData` had two
        // AdtIds — the builtin (1011/1050/1040/1030) and the def-map's
        // (e.g. Adt9 for Option) — producing "Adt1010 vs Adt9" mismatches.
        {
            // Result<T, E> at AdtId(1011) — already registered as AdtDef.
            if let Some(def) = self.adt_defs.get(&AdtId::from_usize(1011)).cloned() {
                self.register_adt_with_name(
                    self.resolver.intern("Result"),
                    AdtId::from_usize(1011),
                    def,
                );
            }
            // Box<T> at AdtId(1040).
            if let Some(def) = self.adt_defs.get(&AdtId::from_usize(1040)).cloned() {
                self.register_adt_with_name(
                    self.resolver.intern("Box"),
                    AdtId::from_usize(1040),
                    def,
                );
            }
            // Vec<T> at AdtId(1020) — already has a name mapping at line
            // 1509, but be defensive in case that changes.
            if let Some(def) = self.adt_defs.get(&AdtId::from_usize(1020)).cloned() {
                self.register_adt_with_name(
                    self.resolver.intern("Vec"),
                    AdtId::from_usize(1020),
                    def,
                );
            }
            // String at AdtId(1050) — has a mapping at line 1744, defensive.
            if let Some(def) = self.adt_defs.get(&AdtId::from_usize(1050)).cloned() {
                self.register_adt_with_name(
                    self.resolver.intern("String"),
                    AdtId::from_usize(1050),
                    def,
                );
            }
            // PhantomData<T> at AdtId(1030).
            if let Some(def) = self.adt_defs.get(&AdtId::from_usize(1030)).cloned() {
                self.register_adt_with_name(
                    self.resolver.intern("PhantomData"),
                    AdtId::from_usize(1030),
                    def,
                );
            }
            // UnsafeCell<T> at AdtId(1005).
            if let Some(def) = self.adt_defs.get(&AdtId::from_usize(1005)).cloned() {
                self.register_adt_with_name(
                    self.resolver.intern("UnsafeCell"),
                    AdtId::from_usize(1005),
                    def,
                );
            }
        }

        self.register_builtin_methods();

        // Register builtin/lang TRAITS by name so `impl Future for X`,
        // `T: Clone`, `impl Drop for Y`, `T: Deref`, etc. resolve. The table
        // itself lives in `builtin_traits::BuiltinTraitDef` — the trait-side
        // mirror of `BuiltinAdt` — and is driven through the sink impl above
        // so this table and the pipeline's solver bootstrap cannot drift
        // apart again (the solver's copy had already dropped `Default`/`Any`
        // once). Trait ids are fixed and disjoint from ADT ids (ADTs use
        // 1000–1040; traits occupy the reserved 2001..3000 range).
        crate::builtin_traits::BuiltinTraitDef::register_all(self);
    }

    /// Populate the builtin inherent-method table (`builtin_method_fns`) for the
    /// collection/enum types the stdlib calls through method syntax but which
    /// have no user `impl` block (`Vec`, `String`, `Result`, `Option`). Method
    /// signatures use `TyKind::Param(i)` to denote the *receiver's* generic
    /// arguments (0 = `T`, 1 = `E` for `Result`/`Option`'s single param); the
    /// call site instantiates them against the receiver's substitution.
    /// stdlib-completion.
    fn register_builtin_methods(&mut self) {
        let t_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: self.resolver.intern("T"),
        }));
        let _e_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 1,
            name: self.resolver.intern("E"),
        }));
        // `U` — the fresh return-type parameter for the combinators
        // (`map`, `map_or`). NOT a receiver generic: it is instantiated to a
        // fresh inference variable at the call site by `try_builtin_method`'s
        // "missing param" pass (it does not appear in the receiver's subst).
        let _u_var = self.mk_ty(TyKind::Param(ParamTy {
            index: 2,
            name: self.resolver.intern("U"),
        }));
        let usize_ty = self.mk_ty(TyKind::Uint(UintTy::Usize));
        let bool_ty = Ty::BOOL;
        let str_ty = self.mk_ty(TyKind::String);
        let u8_ty = self.mk_ty(TyKind::Uint(UintTy::U8));
        let slice_u8 = self.mk_ty(TyKind::Slice(u8_ty));

        // Precompute every method's output type so the registration closure
        // only mutates the table (avoids holding `&mut self` across repeated
        // `self.mk_ty` calls, which the borrow checker rejects).
        let vec_id = AdtId::from_usize(1020);
        let string_id = AdtId::from_usize(1050);
        let result_id = AdtId::from_usize(1011);
        let option_id = AdtId::from_usize(1010);
        let slice_id = AdtId::from_usize(1060);
        let str_id = AdtId::from_usize(1061);
        let box_id = AdtId::from_usize(1040);
        let unsafe_cell_id = AdtId::from_usize(1005);

        let vec_as_ptr = self.mk_ty(TyKind::RawPtr(t_var, Mutability::Not));
        let vec_as_mut_ptr = self.mk_ty(TyKind::RawPtr(t_var, Mutability::Mut));
        let u8_as_ptr = self.mk_ty(TyKind::RawPtr(u8_ty, Mutability::Not));
        let u8_as_mut_ptr = self.mk_ty(TyKind::RawPtr(u8_ty, Mutability::Mut));
        // Script 374: `String` now has 0 generic params (matches stdlib decl).
        let string_subst = self.intern_substitution(vec![]);
        let string_ty = self.mk_ty(TyKind::Adt(string_id, string_subst));
        let slice_as_ptr = self.mk_ty(TyKind::RawPtr(t_var, Mutability::Not));
        let slice_as_mut_ptr = self.mk_ty(TyKind::RawPtr(t_var, Mutability::Mut));
        let option_subst = self.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let option_ty = self.mk_ty(TyKind::Adt(option_id, option_subst));
        // Associated-function output types (no receiver). `Vec<T>` and friends
        // carry the element type as `Param(0)` so the caller can instantiate.
        let vec_subst = self.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let vec_ty = self.mk_ty(TyKind::Adt(vec_id, vec_subst));
        let result_subst =
            self.intern_substitution(vec![GenericArg::Ty(t_var), GenericArg::Ty(_e_var)]);
        let result_ty = self.mk_ty(TyKind::Adt(result_id, result_subst));
        // `str::from_utf8(&[u8]) -> Result<&str, Utf8Error>`: both halves are
        // concrete. An unconstrained error parameter zonked to `Ty::UNKNOWN`,
        // whose `Result<&str, UNKNOWN>` has no usable layout on the LLVM
        // backend (`unsupported intrinsic from_utf8 ... dst={}`). Callers
        // that want a different error type use `.map_err(...)`, which does
        // not require the builtin's own error to be a type variable.
        let str_ref_ty = self.mk_ty(TyKind::Ref(Region::Erased, str_ty, Mutability::Not));
        let ref_slice_u8_ty = self.mk_ty(TyKind::Ref(Region::Erased, slice_u8, Mutability::Not));
        let str_from_utf8_subst =
            self.intern_substitution(vec![GenericArg::Ty(str_ref_ty), GenericArg::Ty(Ty::UNIT)]);
        let str_from_utf8_result = self.mk_ty(TyKind::Adt(result_id, str_from_utf8_subst));
        let str_find_subst = self.intern_substitution(vec![GenericArg::Ty(usize_ty)]);
        let str_find_result = self.mk_ty(TyKind::Adt(option_id, str_find_subst));
        let box_subst = self.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let box_ty = self.mk_ty(TyKind::Adt(box_id, box_subst));
        // The compiler's builtin `Box<T>` is a `Deref` type even though the
        // stdlib's `impl<T> Deref for Box<T>` lives in `glyim-lang-alloc/lib/
        // boxed.g`, which is not part of the assembled set. Register the
        // Deref template directly so `*boxed_value` and Box autoref resolve.
        // `Box<T>::Target = T`, and `T` is `Param(0)` here.
        let box_target = self.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: self.resolver.intern("T"),
        }));
        self.register_deref_impl(box_ty, box_target);

        // `Vec<T>: Deref<Target = [T]>` and `String: Deref<Target = str>`.
        // The stdlib's `impl Deref for Vec<T>` lives in
        // `glyim-lang-alloc/lib/vec.g` / `boxed.g`, neither of which is in
        // the assembled set, so register the builtin templates directly.
        // Without them `&Vec<u8>` cannot coerce to `&[u8]` and every
        // `buf.as_slice()`/`&vec[..]`-style use fails to unify.
        let vec_target = self.mk_ty(TyKind::Slice(t_var));
        self.register_deref_impl(vec_ty, vec_target);
        let str_target = str_ty;
        self.register_deref_impl(string_ty, str_target);
        let unsafe_cell_subst = self.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let unsafe_cell_ty = self.mk_ty(TyKind::Adt(unsafe_cell_id, unsafe_cell_subst));
        let ucell_mut_ptr = self.mk_ty(TyKind::RawPtr(t_var, Mutability::Mut));
        let ucell_mut_ref = self.mk_ty(TyKind::Ref(Region::Erased, t_var, Mutability::Mut));
        // `&[T]` — used by `Vec::extend_from_slice` / `<[T]>::copy_from_slice`
        // (both take a `&[T]` sibling slice of the *same* element type).
        // Bind the inner slice type to a local so the two `mk_ty` calls don't
        // overlap on `&mut self`.
        let slice_t = self.mk_ty(TyKind::Slice(t_var));
        let ref_slice_t = self.mk_ty(TyKind::Ref(Region::Erased, slice_t, Mutability::Not));

        // Atomic/Ordering/ExitStatus helper types (precomputed so the entry
        // list below doesn't hold two `&mut self` borrows across a call).
        let ordering_ty = {
            let s = self.intern_substitution(vec![]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1015), s))
        };
        let atomic_bool_ty = {
            let s = self.intern_substitution(vec![]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1016), s))
        };
        let atomic_usize_ty = {
            let s = self.intern_substitution(vec![]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1017), s))
        };
        let atomic_u8_ty = {
            let s = self.intern_substitution(vec![]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1018), s))
        };
        let result_bool_bool = {
            let s =
                self.intern_substitution(vec![GenericArg::Ty(bool_ty), GenericArg::Ty(bool_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1011), s))
        };
        let result_usize_usize = {
            let s =
                self.intern_substitution(vec![GenericArg::Ty(usize_ty), GenericArg::Ty(usize_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1011), s))
        };
        let i32_ty = self.mk_ty(TyKind::Int(IntTy::I32));
        let i64_ty = self.mk_ty(TyKind::Int(IntTy::I64));
        let u32_ty = self.mk_ty(TyKind::Uint(UintTy::U32));
        let u64_ty = self.mk_ty(TyKind::Uint(UintTy::U64));
        // `Option<u64>` / `Option<usize>` for `checked_add`/`checked_sub`.
        let option_u64_ty = {
            let s = self.intern_substitution(vec![GenericArg::Ty(u64_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1010), s))
        };
        let option_usize_ty = {
            let s = self.intern_substitution(vec![GenericArg::Ty(usize_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1010), s))
        };
        let option_i32_ty = {
            let s = self.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1010), s))
        };
        let option_i64_ty = {
            let s = self.intern_substitution(vec![GenericArg::Ty(i64_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1010), s))
        };
        // `Option<&T>` for `Option::as_ref`.
        let option_ref_t_ty = {
            let ref_t = self.mk_ty(TyKind::Ref(Region::Erased, t_var, Mutability::Not));
            let s = self.intern_substitution(vec![GenericArg::Ty(ref_t)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1010), s))
        };
        // `&Vec<T>` / `&[T]` for `Vec::as_slice` / `Vec::as_ref`.
        let ref_slice_t_for_vec = {
            let s = self.mk_ty(TyKind::Slice(t_var));
            self.mk_ty(TyKind::Ref(Region::Erased, s, Mutability::Not))
        };
        // `&String` for `Vec<T>::as_str`? no, `String::as_str` -> `&str`.
        let ref_str_ty = self.mk_ty(TyKind::Ref(Region::Erased, str_ty, Mutability::Not));
        // `Option<&str>` — for `Option::as_str`? not used; skip.
        // String <-> Vec conversions: `String::into_bytes` -> `Vec<u8>`.
        let vec_u8_ty = {
            let s = self.intern_substitution(vec![GenericArg::Ty(u8_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1020), s))
        };
        // Script 366: `String::from_utf8(Vec<u8>) -> Result<String, Vec<u8>>`.
        // Precomputed here because `self.mk_ty` needs `&mut self` and cannot
        // be called inside the entries vec literal (which already borrows it).
        let string_from_utf8_result = {
            let s = self
                .intern_substitution(vec![GenericArg::Ty(string_ty), GenericArg::Ty(vec_u8_ty)]);
            self.mk_ty(TyKind::Adt(result_id, s))
        };
        // `String::as_str` output is `&str`.
        // `Vec<T>::into_iter`/`iter_mut` — skip for now (needs iterator machinery).
        let ref_slice_u8_for_bytes = {
            let s = self.mk_ty(TyKind::Slice(u8_ty));
            self.mk_ty(TyKind::Ref(Region::Erased, s, Mutability::Not))
        };
        let char_ty = self.mk_ty(TyKind::Char);
        let vec_char_ty = {
            let s = self.intern_substitution(vec![GenericArg::Ty(char_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1020), s))
        };
        let ref_slice_t_ty = {
            let s = self.mk_ty(TyKind::Slice(t_var));
            self.mk_ty(TyKind::Ref(Region::Erased, s, Mutability::Not))
        };
        let ref_mut_slice_t_ty = {
            let s = self.mk_ty(TyKind::Slice(t_var));
            self.mk_ty(TyKind::Ref(Region::Erased, s, Mutability::Mut))
        };
        let option_ref_t_ty2 = {
            let s = self.intern_substitution(vec![GenericArg::Ty(ref_slice_t_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1010), s))
        };
        let tuple_ref_slice_pair = {
            let s = self.intern_substitution(vec![
                GenericArg::Ty(ref_slice_t_ty),
                GenericArg::Ty(ref_slice_t_ty),
            ]);
            self.mk_ty(TyKind::Tuple(s))
        };
        let option_u32_ty = {
            let s = self.intern_substitution(vec![GenericArg::Ty(u32_ty)]);
            self.mk_ty(TyKind::Adt(AdtId::from_usize(1010), s))
        };

        // (adt_id, method_name, inputs, output) tuples.
        // `fn(T) -> U` / `fn(T) -> bool` for `map_or` / `map` closure args.
        // Without a `FnPtr` shape here, the closure arg is typed as bare
        // `Param(0)` and the closure's own param `m` stays a bare inference
        // var — `m.is_file()` then fails ("no method `is_file` on type").
        let _fn_t_to_t = {
            let inputs = self.intern_substitution(vec![GenericArg::Ty(t_var)]);
            self.mk_ty(TyKind::FnPtr(crate::FnSig {
                inputs,
                output: t_var,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            }))
        };
        let _fn_t_to_bool = {
            let inputs = self.intern_substitution(vec![GenericArg::Ty(t_var)]);
            self.mk_ty(TyKind::FnPtr(crate::FnSig {
                inputs,
                output: bool_ty,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            }))
        };
        // `fn(T) -> U` for the value-transforming combinators (`map`,
        // `map_or`). The output `U` is the fresh `_u_var` above, NOT the
        // receiver's `T`.
        // `fn(E) -> U` for `Result::map_err` — transforms the error type.
        let fn_e_to_u = {
            let inputs = self.intern_substitution(vec![GenericArg::Ty(_e_var)]);
            self.mk_ty(TyKind::FnPtr(crate::FnSig {
                inputs,
                output: _u_var,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            }))
        };
        // `Result<T, U>` — the output of `map_err`.
        let result_t_u_subst =
            self.intern_substitution(vec![GenericArg::Ty(t_var), GenericArg::Ty(_u_var)]);
        let result_t_u_ty = self.mk_ty(TyKind::Adt(result_id, result_t_u_subst));

        let fn_t_to_u = {
            let inputs = self.intern_substitution(vec![GenericArg::Ty(t_var)]);
            self.mk_ty(TyKind::FnPtr(crate::FnSig {
                inputs,
                output: _u_var,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            }))
        };
        // `Result<U, E>` and `Option<U>` — the outputs of `map`.
        let result_u_subst =
            self.intern_substitution(vec![GenericArg::Ty(_u_var), GenericArg::Ty(_e_var)]);
        let result_u_ty = self.mk_ty(TyKind::Adt(result_id, result_u_subst));
        let option_u_subst = self.intern_substitution(vec![GenericArg::Ty(_u_var)]);
        let option_u_ty = self.mk_ty(TyKind::Adt(option_id, option_u_subst));

        let entries: Vec<(AdtId, &str, Vec<Ty>, Ty)> = vec![
            // Vec<T>
            (vec_id, "len", vec![], usize_ty),
            (vec_id, "capacity", vec![], usize_ty),
            (vec_id, "as_ptr", vec![], vec_as_ptr),
            (vec_id, "as_mut_ptr", vec![], vec_as_mut_ptr),
            (vec_id, "set_len", vec![usize_ty], Ty::UNIT),
            (vec_id, "push", vec![t_var], Ty::UNIT),
            (vec_id, "is_empty", vec![], bool_ty),
            (vec_id, "clear", vec![], Ty::UNIT),
            (vec_id, "extend_from_slice", vec![ref_slice_t], Ty::UNIT),
            (vec_id, "clone", vec![], vec_ty),
            // String (element u8)
            (string_id, "len", vec![], usize_ty),
            (string_id, "capacity", vec![], usize_ty),
            (string_id, "as_str", vec![], ref_str_ty),
            (string_id, "as_ptr", vec![], u8_as_ptr),
            (string_id, "as_mut_ptr", vec![], u8_as_mut_ptr),
            (string_id, "set_len", vec![usize_ty], Ty::UNIT),
            (string_id, "push", vec![u8_ty], Ty::UNIT),
            (string_id, "to_string", vec![], string_ty),
            // Result<T, E>
            (result_id, "is_ok", vec![], bool_ty),
            (result_id, "is_err", vec![], bool_ty),
            (result_id, "unwrap_or", vec![t_var], t_var),
            (result_id, "unwrap_or_default", vec![], t_var),
            (result_id, "expect", vec![str_ty], t_var),
            // Option<T>
            (option_id, "is_some", vec![], bool_ty),
            (option_id, "is_none", vec![], bool_ty),
            (option_id, "unwrap_or", vec![t_var], t_var),
            (option_id, "unwrap_or_default", vec![], t_var),
            (option_id, "expect", vec![str_ty], t_var),
            (option_id, "take", vec![], option_ty),
            // Slice [T]
            (slice_id, "len", vec![], usize_ty),
            (slice_id, "as_ptr", vec![], slice_as_ptr),
            (slice_id, "as_mut_ptr", vec![], slice_as_mut_ptr),
            (slice_id, "is_empty", vec![], bool_ty),
            (slice_id, "copy_from_slice", vec![ref_slice_t], Ty::UNIT),
            (slice_id, "clone", vec![], slice_t),
            // str
            (str_id, "len", vec![], usize_ty),
            (str_id, "as_str", vec![], ref_str_ty),
            (str_id, "is_empty", vec![], bool_ty),
            // `String` (capital) resolves to `TyKind::String` in this
            // compiler, which routes method lookup to the `str_id` (1061)
            // table rather than the `string_id` (1050) table. Mirror the
            // mutating String methods here so `s.push(b)` / `s.push_str(..)`
            // resolve on a `String` value.
            (str_id, "push", vec![u8_ty], Ty::UNIT),
            (str_id, "push_str", vec![ref_str_ty], Ty::UNIT),
            (str_id, "set_len", vec![usize_ty], Ty::UNIT),
            (str_id, "capacity", vec![], usize_ty),
            (str_id, "clear", vec![], Ty::UNIT),
            (str_id, "as_ptr", vec![], u8_as_ptr),
            (str_id, "as_mut_ptr", vec![], u8_as_mut_ptr),
            (
                str_id,
                "as_bytes",
                vec![],
                self.mk_ty(TyKind::Ref(Region::Erased, slice_u8, Mutability::Not)),
            ),
            (str_id, "to_string", vec![], string_ty),
            (
                str_id,
                "from_utf8",
                vec![ref_slice_u8_ty],
                str_from_utf8_result,
            ),
            (str_id, "find", vec![str_ty], str_find_result),
            // Inherent associated functions (path-style `Vec::new()`, called
            // through `check_path`'s `Adt::fn` branch, not `recv.method()`).
            (vec_id, "new", vec![], vec_ty),
            (vec_id, "with_capacity", vec![usize_ty], vec_ty),
            (vec_id, "from", vec![], vec_ty),
            (vec_id, "from_raw_parts", vec![], vec_ty),
            (string_id, "new", vec![], string_ty),
            (string_id, "with_capacity", vec![usize_ty], string_ty),
            (string_id, "from", vec![ref_str_ty], string_ty),
            (
                string_id,
                "from_utf8",
                vec![vec_u8_ty],
                string_from_utf8_result,
            ),
            (
                string_id,
                "from_utf8_lossy",
                vec![ref_slice_u8_ty],
                string_ty,
            ),
            (string_id, "from_str", vec![], result_ty),
            (result_id, "unwrap", vec![], t_var),
            (result_id, "unwrap_or_else", vec![], t_var),
            (result_id, "map", vec![fn_t_to_u], result_u_ty),
            // `Result<T, E>::map_or<U>(self, default: U, f: fn(T) -> U) -> U`
            // — the default and the closure's return share the SAME fresh U,
            // and U is the method's return type. Using the receiver's E here
            // (the previous signature) unified `false: bool` with `E = Error`
            // for `Result<_, Error>::map_or(false, ..)`, which is the source
            // of the `bool vs Adt21` diagnostic family.
            // `Result<T, E>::map_err<F, O: FnOnce(E) -> O>(self, op: O) -> Result<T, F>`
            (result_id, "map_err", vec![fn_e_to_u], result_t_u_ty),
            (result_id, "map_or", vec![_u_var, fn_t_to_u], _u_var),
            (option_id, "unwrap", vec![], t_var),
            (option_id, "unwrap_or_else", vec![], t_var),
            // `Option<T>::map<U>(self, f: fn(T) -> U) -> Option<U>`
            (option_id, "map", vec![fn_t_to_u], option_u_ty),
            // Ordering — unit variants only, no methods.
            // AtomicBool
            (
                AdtId::from_usize(1016),
                "new",
                vec![bool_ty],
                atomic_bool_ty,
            ),
            (AdtId::from_usize(1016), "load", vec![ordering_ty], bool_ty),
            (
                AdtId::from_usize(1016),
                "store",
                vec![bool_ty, ordering_ty],
                Ty::UNIT,
            ),
            (
                AdtId::from_usize(1016),
                "compare_exchange",
                vec![bool_ty, bool_ty, ordering_ty],
                result_bool_bool,
            ),
            (
                AdtId::from_usize(1016),
                "fetch_and",
                vec![bool_ty, ordering_ty],
                bool_ty,
            ),
            (
                AdtId::from_usize(1016),
                "fetch_or",
                vec![bool_ty, ordering_ty],
                bool_ty,
            ),
            // AtomicUsize
            (
                AdtId::from_usize(1017),
                "new",
                vec![usize_ty],
                atomic_usize_ty,
            ),
            (AdtId::from_usize(1017), "load", vec![ordering_ty], usize_ty),
            (
                AdtId::from_usize(1017),
                "store",
                vec![usize_ty, ordering_ty],
                Ty::UNIT,
            ),
            (
                AdtId::from_usize(1017),
                "fetch_add",
                vec![usize_ty, ordering_ty],
                usize_ty,
            ),
            (
                AdtId::from_usize(1017),
                "fetch_sub",
                vec![usize_ty, ordering_ty],
                usize_ty,
            ),
            (
                AdtId::from_usize(1017),
                "compare_exchange",
                vec![usize_ty, usize_ty, ordering_ty],
                result_usize_usize,
            ),
            // AtomicU8
            (AdtId::from_usize(1018), "new", vec![u8_ty], atomic_u8_ty),
            (AdtId::from_usize(1018), "load", vec![ordering_ty], u8_ty),
            (
                AdtId::from_usize(1018),
                "store",
                vec![u8_ty, ordering_ty],
                Ty::UNIT,
            ),
            // ExitStatus
            (AdtId::from_usize(1022), "code", vec![], i32_ty),
            (AdtId::from_usize(1022), "success", vec![], bool_ty),
            // Vec — additional methods
            (vec_id, "join", vec![str_ty], string_ty),
            (vec_id, "as_slice", vec![], ref_slice_t_for_vec),
            (vec_id, "as_ref", vec![], ref_slice_t_for_vec),
            (vec_id, "insert", vec![usize_ty, t_var], Ty::UNIT),
            (vec_id, "remove", vec![usize_ty], t_var),
            (vec_id, "pop", vec![], option_ty),
            (vec_id, "reserve", vec![usize_ty], Ty::UNIT),
            (vec_id, "truncate", vec![usize_ty], Ty::UNIT),
            // String — additional
            (string_id, "as_str", vec![], ref_str_ty),
            (string_id, "as_bytes", vec![], ref_slice_u8_for_bytes),
            (string_id, "into_bytes", vec![], vec_u8_ty),
            (string_id, "push_str", vec![ref_str_ty], Ty::UNIT),
            (string_id, "clear", vec![], Ty::UNIT),
            (string_id, "is_empty", vec![], bool_ty),
            (string_id, "chars", vec![], vec_char_ty),
            // Option — additional
            (option_id, "as_ref", vec![], option_ref_t_ty),
            (option_id, "is_none_or", vec![], bool_ty),
            // Slice — additional (Vec/slice parity)
            (slice_id, "iter", vec![], ref_slice_t_ty),
            (slice_id, "iter_mut", vec![], ref_mut_slice_t_ty),
            (slice_id, "to_vec", vec![], vec_ty),
            (slice_id, "get", vec![usize_ty], option_ref_t_ty2),
            (slice_id, "split_at", vec![usize_ty], tuple_ref_slice_pair),
            // Script 266/274: `<[T]>::from_raw_parts(ptr, len)` — used by
            // vec.g's `as_slice`. Returns `&[T]`, matching the stdlib's
            // expected signature (the earlier `slice_t` bare-slice return
            // introduced a `&[?ty; _] vs [T]` mismatch against the other
            // branch of `as_slice`).
            (
                slice_id,
                "from_raw_parts",
                vec![self.mk_ty(TyKind::RawPtr(t_var, Mutability::Not)), usize_ty],
                ref_slice_t,
            ),
            // Box<T>
            (box_id, "new", vec![t_var], box_ty),
            (
                box_id,
                "into_raw",
                vec![box_ty],
                self.mk_ty(TyKind::RawPtr(t_var, Mutability::Mut)),
            ),
            (
                box_id,
                "from_raw",
                vec![self.mk_ty(TyKind::RawPtr(t_var, Mutability::Mut))],
                box_ty,
            ),
            (
                box_id,
                "leak",
                vec![box_ty],
                self.mk_ty(TyKind::Ref(Region::Erased, t_var, Mutability::Mut)),
            ),
            (
                box_id,
                "as_ptr",
                vec![],
                self.mk_ty(TyKind::RawPtr(t_var, Mutability::Not)),
            ),
            // UnsafeCell<T> — used by stdlib's `Mutex`/`RwLock` via
            // `self.inner.get()`/`UnsafeCell::new(...)`. The receiver type is
            // the *builtin* `UnsafeCell` (AdtId 1005), not any user decl, so
            // no impl-scan match is possible and these must live here.
            (unsafe_cell_id, "new", vec![t_var], unsafe_cell_ty),
            (unsafe_cell_id, "get", vec![], ucell_mut_ptr),
            (unsafe_cell_id, "get_mut", vec![], ucell_mut_ref),
            (unsafe_cell_id, "into_inner", vec![], t_var),
        ];

        // Bit / power-of-two / zero helper methods on the primitive
        // numeric types. Registered here (keyed on the primitive `Ty`) so
        // that `usize::next_power_of_two`, `u32::is_power_of_two`, etc.
        // resolve inside the stdlib's `raw_vec.g` / `alloc.g` without
        // requiring a real impl block on a primitive type (which the
        // language does not permit).
        let prim_bit_methods: Vec<(Ty, &str, Vec<Ty>, Ty)> = vec![
            (usize_ty, "is_power_of_two", vec![], bool_ty),
            (usize_ty, "next_power_of_two", vec![], usize_ty),
            (usize_ty, "leading_zeros", vec![], u32_ty),
            (usize_ty, "trailing_zeros", vec![], u32_ty),
            (usize_ty, "count_ones", vec![], u32_ty),
            (usize_ty, "count_zeros", vec![], u32_ty),
            (usize_ty, "leading_ones", vec![], u32_ty),
            (usize_ty, "trailing_ones", vec![], u32_ty),
            (u32_ty, "is_power_of_two", vec![], bool_ty),
            (u32_ty, "next_power_of_two", vec![], u32_ty),
            (u32_ty, "leading_zeros", vec![], u32_ty),
            (u32_ty, "trailing_zeros", vec![], u32_ty),
            (u32_ty, "count_ones", vec![], u32_ty),
            (u32_ty, "count_zeros", vec![], u32_ty),
            (u32_ty, "leading_ones", vec![], u32_ty),
            (u32_ty, "trailing_ones", vec![], u32_ty),
            (u64_ty, "is_power_of_two", vec![], bool_ty),
            (u64_ty, "next_power_of_two", vec![], u64_ty),
            (u64_ty, "leading_zeros", vec![], u32_ty),
            (u64_ty, "trailing_zeros", vec![], u32_ty),
            (u64_ty, "count_ones", vec![], u32_ty),
            (u64_ty, "count_zeros", vec![], u32_ty),
            (u64_ty, "leading_ones", vec![], u32_ty),
            (u64_ty, "trailing_ones", vec![], u32_ty),
            (u8_ty, "is_power_of_two", vec![], bool_ty),
            (u8_ty, "next_power_of_two", vec![], u8_ty),
            (u8_ty, "leading_zeros", vec![], u32_ty),
            (u8_ty, "trailing_zeros", vec![], u32_ty),
            (u8_ty, "count_ones", vec![], u32_ty),
            (u8_ty, "count_zeros", vec![], u32_ty),
            (u8_ty, "leading_ones", vec![], u32_ty),
            (u8_ty, "trailing_ones", vec![], u32_ty),
            // Script 225: min/max/abs/clamp on integer receivers. The stdlib's
            // raw_vec.g calls `required_cap.next_power_of_two().max(8)`; without
            // these, the receiver is a valid `Uint(Usize)` but the method
            // lookup returns None.
            (usize_ty, "max", vec![usize_ty], usize_ty),
            (usize_ty, "min", vec![usize_ty], usize_ty),
            (usize_ty, "clamp", vec![usize_ty, usize_ty], usize_ty),
            (u64_ty, "max", vec![u64_ty], u64_ty),
            (u64_ty, "min", vec![u64_ty], u64_ty),
            (u32_ty, "max", vec![u32_ty], u32_ty),
            (u32_ty, "min", vec![u32_ty], u32_ty),
            (u8_ty, "max", vec![u8_ty], u8_ty),
            (u8_ty, "min", vec![u8_ty], u8_ty),
            (i32_ty, "max", vec![i32_ty], i32_ty),
            (i32_ty, "min", vec![i32_ty], i32_ty),
            (i32_ty, "abs", vec![], i32_ty),
        ];
        for (recv_ty, name, inputs, output) in prim_bit_methods {
            let fn_id = FnDefId::from_usize(self.next_builtin_fn_id);
            self.next_builtin_fn_id -= 1;
            let n = self.resolver.intern(name);
            let inputs_subst =
                self.intern_substitution(inputs.iter().map(|t| GenericArg::Ty(*t)).collect());
            let sig = FnSig {
                inputs: inputs_subst,
                output,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            };
            self.fn_sigs.insert(fn_id, sig.clone());
            self.primitive_method_fns.insert((recv_ty, n), (fn_id, sig));
        }

        // Primitive numeric methods (keyed on the primitive `Ty`).
        let prim_entries: Vec<(Ty, &str, Vec<Ty>, Ty)> = vec![
            // u64
            (u64_ty, "checked_add", vec![u64_ty], option_u64_ty),
            (u64_ty, "checked_sub", vec![u64_ty], option_u64_ty),
            (u64_ty, "checked_mul", vec![u64_ty], option_u64_ty),
            (u64_ty, "saturating_add", vec![u64_ty], u64_ty),
            (u64_ty, "saturating_sub", vec![u64_ty], u64_ty),
            (u64_ty, "saturating_mul", vec![u64_ty], u64_ty),
            (u64_ty, "wrapping_add", vec![u64_ty], u64_ty),
            (u64_ty, "wrapping_sub", vec![u64_ty], u64_ty),
            (u64_ty, "wrapping_mul", vec![u64_ty], u64_ty),
            // u32
            (u32_ty, "checked_add", vec![u32_ty], option_u32_ty),
            (u32_ty, "checked_sub", vec![u32_ty], option_u32_ty),
            (u32_ty, "checked_mul", vec![u32_ty], option_u32_ty),
            (u32_ty, "saturating_sub", vec![u32_ty], u32_ty),
            (u32_ty, "saturating_add", vec![u32_ty], u32_ty),
            (u32_ty, "saturating_mul", vec![u32_ty], u32_ty),
            (u32_ty, "wrapping_add", vec![u32_ty], u32_ty),
            (u32_ty, "wrapping_sub", vec![u32_ty], u32_ty),
            (u32_ty, "wrapping_mul", vec![u32_ty], u32_ty),
            // usize
            (usize_ty, "checked_add", vec![usize_ty], option_usize_ty),
            (usize_ty, "checked_sub", vec![usize_ty], option_usize_ty),
            (usize_ty, "checked_mul", vec![usize_ty], option_usize_ty),
            (usize_ty, "saturating_add", vec![usize_ty], usize_ty),
            (usize_ty, "saturating_sub", vec![usize_ty], usize_ty),
            (usize_ty, "saturating_mul", vec![usize_ty], usize_ty),
            (usize_ty, "wrapping_add", vec![usize_ty], usize_ty),
            (usize_ty, "wrapping_sub", vec![usize_ty], usize_ty),
            (usize_ty, "wrapping_mul", vec![usize_ty], usize_ty),
            (i32_ty, "saturating_add", vec![i32_ty], i32_ty),
            (i32_ty, "saturating_sub", vec![i32_ty], i32_ty),
            (i32_ty, "saturating_mul", vec![i32_ty], i32_ty),
            (i64_ty, "saturating_add", vec![i64_ty], i64_ty),
            (i64_ty, "saturating_sub", vec![i64_ty], i64_ty),
            (i64_ty, "saturating_mul", vec![i64_ty], i64_ty),
            (i32_ty, "wrapping_add", vec![i32_ty], i32_ty),
            (i32_ty, "wrapping_sub", vec![i32_ty], i32_ty),
            (i32_ty, "wrapping_mul", vec![i32_ty], i32_ty),
            (i64_ty, "wrapping_add", vec![i64_ty], i64_ty),
            (i64_ty, "wrapping_sub", vec![i64_ty], i64_ty),
            (i64_ty, "wrapping_mul", vec![i64_ty], i64_ty),
            (i32_ty, "checked_add", vec![i32_ty], option_i32_ty),
            (i32_ty, "checked_sub", vec![i32_ty], option_i32_ty),
            (i32_ty, "checked_mul", vec![i32_ty], option_i32_ty),
            (i64_ty, "checked_add", vec![i64_ty], option_i64_ty),
            (i64_ty, "checked_sub", vec![i64_ty], option_i64_ty),
            (i64_ty, "checked_mul", vec![i64_ty], option_i64_ty),
        ];
        for (recv_ty, name, inputs, output) in prim_entries {
            let fn_id = FnDefId::from_usize(self.next_builtin_fn_id);
            self.next_builtin_fn_id -= 1;
            let n = self.resolver.intern(name);
            let inputs_subst =
                self.intern_substitution(inputs.iter().map(|t| GenericArg::Ty(*t)).collect());
            let sig = FnSig {
                inputs: inputs_subst,
                output,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            };
            self.fn_sigs.insert(fn_id, sig.clone());
            self.primitive_method_fns.insert((recv_ty, n), (fn_id, sig));
        }

        for (adt_id, name, inputs, output) in entries {
            let fn_id = FnDefId::from_usize(self.next_builtin_fn_id);
            if std::env::var("GLYIM_DBG_FNID").is_ok() {
                eprintln!(
                    "[FNID] builtin adt={:?} fn_id={} name={}",
                    adt_id,
                    fn_id.to_raw(),
                    name
                );
            }
            self.next_builtin_fn_id -= 1;
            let n = self.resolver.intern(name);
            let inputs_subst =
                self.intern_substitution(inputs.iter().map(|t| GenericArg::Ty(*t)).collect());
            let sig = FnSig {
                inputs: inputs_subst,
                output,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            };
            // BUILTIN-FN-SIG-REG: codegen resolves the call ABI via
            // `fn_sig(fn_id)`; without this the LLVM backend panics with
            // "no signature registered for function FnDefId(N)".
            self.fn_sigs.insert(fn_id, sig.clone());
            self.builtin_method_fns.insert((adt_id, n), (fn_id, sig));
        }
    }

    /// Look up a builtin inherent method by receiver ADT id + method name.
    /// Returns the synthetic `FnDefId` and the method's `FnSig` template
    /// (generic params as `TyKind::Param` referring to the receiver's generic
    /// args). The caller instantiates the output type against the receiver's
    /// substitution. Returns `None` when no builtin method matches.
    #[must_use]
    pub fn lookup_builtin_method(&self, adt_id: AdtId, name: Name) -> Option<(FnDefId, FnSig)> {
        self.builtin_method_fns
            .get(&(adt_id, name))
            .map(|(id, sig)| (*id, sig.clone()))
    }

    /// Inherent (non-trait) impl method lookup: `Type::method` for a
    /// concrete `impl Type { fn method() }` block.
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

    /// Look up a builtin inherent method on a *primitive* numeric receiver
    /// (`u64::checked_add`, `u32::saturating_sub`, …). Returns `None` for
    /// non-primitive receivers.
    #[must_use]
    pub fn lookup_primitive_method(&self, recv_ty: Ty, name: Name) -> Option<(FnDefId, FnSig)> {
        self.primitive_method_fns
            .get(&(recv_ty, name))
            .map(|(id, sig)| (*id, sig.clone()))
    }
}

/// [`BuiltinTraitSink`](crate::builtin_traits::BuiltinTraitSink) target for
/// the builtin trait registry: interns the trait's source-level name and
/// inserts it under the reserved `TraitDefId` in both `trait_defs` and
/// `trait_by_name`.
///
/// Keeping this impl the only writer of the builtin trait range means the
/// resolver side of the table *is* the registry — `register_builtin_ranges`
/// reduces to a single `BuiltinTraitDef::register_all(self)` call; see
/// [`crate::builtin_traits`] for the parallel-table drift this replaces.
impl crate::builtin_traits::BuiltinTraitSink for TyCtxMut {
    fn register_builtin_trait(&mut self, trait_id: u32, name: &'static str) {
        let n = self.resolver.intern(name);
        let tid = glyim_core::def_id::TraitDefId::from_usize(trait_id as usize);
        self.trait_defs.insert(
            tid,
            crate::TraitDef {
                name: n,
                methods: Vec::new(),
                associated_types: Vec::new(),
            },
        );
        self.trait_by_name.insert(n, tid);
    }
}

impl TypeLookup for TyCtxMut {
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
}

#[cfg(test)]
mod interior_mutability_tests {
    use super::*;
    use glyim_core::interner::Interner;

    #[test]
    fn test_unsafe_cell_is_interior_mutable() {
        let ctx_mut = TyCtxMut::new(Interner::new());
        // register_builtin_ranges is called in new, so UnsafeCell (1005) is registered.
        let ctx = ctx_mut.freeze();
        let unsafe_cell_adt = AdtId::from_usize(1005);
        assert!(ctx.is_interior_mutable_adt(unsafe_cell_adt));
    }

    #[test]
    fn test_cell_is_interior_mutable() {
        // Cell<T> contains UnsafeCell<T> internally.
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        let t_var = ctx_mut.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: ctx_mut.resolver.intern("T"),
        }));
        // Build substitution for UnsafeCell<T>
        let subst = ctx_mut.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let unsafe_cell_ty = ctx_mut.mk_ty(TyKind::Adt(AdtId::from_usize(1005), subst));
        let cell_def = {
            let mut field_defs = IndexVec::new();
            field_defs.push(FieldDef {
                name: ctx_mut.resolver.intern("value"),
                ty: unsafe_cell_ty,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: ctx_mut.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        ctx_mut.register_adt(AdtId::from_usize(1006), cell_def);
        let ctx = ctx_mut.freeze();
        let cell_adt = AdtId::from_usize(1006);
        assert!(ctx.is_interior_mutable_adt(cell_adt));
    }

    #[test]
    fn test_option_builtin_registered() {
        // `Option<T>` is registered as a two-variant enum at id 1010 by
        // register_builtin_ranges (called in `new`).
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        // Build Option<T> type to confirm the ADT exists and is an enum.
        let t_var = ctx_mut.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: ctx_mut.resolver.intern("T"),
        }));
        let opt_subst = ctx_mut.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let option_ty = ctx_mut.mk_ty(TyKind::Adt(AdtId::from_usize(1010), opt_subst));
        let ctx = ctx_mut.freeze();
        match ctx.ty_kind(option_ty) {
            TyKind::Adt(adt_id, _) => {
                assert_eq!(*adt_id, AdtId::from_usize(1010));
                let def = ctx
                    .adt_def(*adt_id)
                    .expect("Option ADT should be registered");
                assert_eq!(def.variants.len(), 2, "Option has None + Some variants");
                assert_eq!(ctx.name_str(def.variants[0].name), "None");
                assert_eq!(ctx.name_str(def.variants[1].name), "Some");
            }
            other => panic!("expected Option ADT, got {other:?}"),
        }
    }

    #[test]
    fn test_plain_struct_not_interior_mutable() {
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
        let plain_def = {
            let mut field_defs = IndexVec::new();
            field_defs.push(FieldDef {
                name: ctx_mut.resolver.intern("x"),
                ty: i32_ty,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: ctx_mut.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        ctx_mut.register_adt(AdtId::from_usize(1007), plain_def);
        let ctx = ctx_mut.freeze();
        let plain_adt = AdtId::from_usize(1007);
        assert!(!ctx.is_interior_mutable_adt(plain_adt));
    }

    #[test]
    fn test_ref_cell_is_interior_mutable() {
        // RefCell<T> contains UnsafeCell<T> internally.
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        let t_var = ctx_mut.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: ctx_mut.resolver.intern("T"),
        }));
        let subst = ctx_mut.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let unsafe_cell_ty = ctx_mut.mk_ty(TyKind::Adt(AdtId::from_usize(1005), subst));
        let ref_cell_def = {
            let mut field_defs = IndexVec::new();
            field_defs.push(FieldDef {
                name: ctx_mut.resolver.intern("value"),
                ty: unsafe_cell_ty,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: ctx_mut.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        ctx_mut.register_adt(AdtId::from_usize(1008), ref_cell_def);
        let ctx = ctx_mut.freeze();
        let ref_cell_adt = AdtId::from_usize(1008);
        assert!(ctx.is_interior_mutable_adt(ref_cell_adt));
    }

    #[test]
    fn test_cache_invalidation_after_registering_cell_field() {
        // Regression for §1.2: the interior-mutability cache must not return a
        // stale `false` for an ADT `A` that transitively contains a `Cell`-like
        // ADT `B`, when `B` is registered *after* `A` was first queried.
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));

        // `B` holds a single `i32` (no interior mutability). Register it first.
        let b_def = {
            let mut field_defs = IndexVec::new();
            field_defs.push(FieldDef {
                name: ctx_mut.resolver.intern("x"),
                ty: i32_ty,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: ctx_mut.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        ctx_mut.register_adt(AdtId::from_usize(2000), b_def);

        // `A` contains `B`. Register it and freeze. A's interior mutability is
        // `false` because `B` is plain here.
        let b_subst = ctx_mut.intern_substitution(vec![]);
        let b_ty = ctx_mut.mk_ty(TyKind::Adt(AdtId::from_usize(2000), b_subst));
        let a_def = {
            let mut field_defs = IndexVec::new();
            field_defs.push(FieldDef {
                name: ctx_mut.resolver.intern("b"),
                ty: b_ty,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: ctx_mut.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        ctx_mut.register_adt(AdtId::from_usize(2001), a_def);
        let ctx = ctx_mut.freeze();
        let a_adt = AdtId::from_usize(2001);
        assert!(
            !ctx.is_interior_mutable_adt(a_adt),
            "A transitively contains plain B -> false"
        );

        // Now re-open the context and make `B` contain `UnsafeCell` (1005), which
        // is interior-mutable. This must invalidate the cached `false` for A.
        let mut ctx_mut2 = TyCtxMut::new(Interner::new());
        // Re-register builtins + B + A the same way, but with B now holding UnsafeCell.
        let t_var = ctx_mut2.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: ctx_mut2.resolver.intern("T"),
        }));
        let unsafe_cell_subst = ctx_mut2.intern_substitution(vec![GenericArg::Ty(t_var)]);
        let unsafe_cell_ty =
            ctx_mut2.mk_ty(TyKind::Adt(AdtId::from_usize(1005), unsafe_cell_subst));
        let b2_def = {
            let mut field_defs = IndexVec::new();
            field_defs.push(FieldDef {
                name: ctx_mut2.resolver.intern("cell"),
                ty: unsafe_cell_ty,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: ctx_mut2.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        ctx_mut2.register_adt(AdtId::from_usize(2000), b2_def);
        let b2_subst = ctx_mut2.intern_substitution(vec![]);
        let b2_ty = ctx_mut2.mk_ty(TyKind::Adt(AdtId::from_usize(2000), b2_subst));
        let a2_def = {
            let mut field_defs = IndexVec::new();
            field_defs.push(FieldDef {
                name: ctx_mut2.resolver.intern("b"),
                ty: b2_ty,
            });
            let field_defs_clone = field_defs.clone();
            AdtDef {
                kind: AdtKind::Struct,
                fields: field_defs,
                variants: vec![VariantDef {
                    name: ctx_mut2.resolver.intern(""),
                    style: crate::adt_def::VariantStyle::Unit,
                    fields: field_defs_clone,
                }],
                generic_params: vec![],
            }
        };
        ctx_mut2.register_adt(AdtId::from_usize(2001), a2_def);
        let ctx2 = ctx_mut2.freeze();
        assert!(
            ctx2.is_interior_mutable_adt(a_adt),
            "after B gains an UnsafeCell, A must recompute true"
        );
        assert!(ctx2.is_interior_mutable_adt(AdtId::from_usize(2000)));
    }
}

#[cfg(test)]
mod subst_ty_tests {
    use super::*;
    use crate::const_val::*;
    use glyim_core::interner::Interner;
    use glyim_core::primitives::{IntTy, UintTy};
    use rustc_hash::FxHashMap;

    /// Phase 2 (`GLYIM_DESTUB_PLAN)`: `subst_ty` must substitute the array
    /// element type. A `[T; 3]` with `T = Param(0)` substituted by `{0: i32}`
    /// must yield `[i32; 3]` (previously the `_ => ty` fallback returned the
    /// array unchanged, leaving `Param(0)` as the element).
    #[test]
    fn subst_ty_substitutes_array_element() {
        let mut tcx = TyCtxMut::new(Interner::new());
        let i32_ty = tcx.mk_ty(TyKind::Int(IntTy::I32));
        let usize_ty = tcx.mk_ty(TyKind::Uint(UintTy::Usize));
        let param0 = tcx.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: tcx.resolver.intern("T"),
        }));
        let len = Const {
            kind: ConstKind::Int(3),
            ty: usize_ty,
        };
        let arr = tcx.mk_ty(TyKind::Array(param0, len));

        let subst = FxHashMap::from_iter([(0u32, GenericArg::Ty(i32_ty))]);
        let result = tcx.subst_ty(arr, &subst);

        match tcx.ty_kind(result) {
            TyKind::Array(inner, _) => {
                assert_eq!(*inner, i32_ty, "array element must be substituted to i32");
            }
            other => panic!("expected Array, got {other:?}"),
        }
    }

    #[test]
    fn subst_ty_substitutes_const_param_array_length() {
        let mut tcx = TyCtxMut::new(Interner::new());
        let i32_ty = tcx.mk_ty(TyKind::Int(IntTy::I32));
        let usize_ty = tcx.mk_ty(TyKind::Uint(UintTy::Usize));
        let elem_param = tcx.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: tcx.resolver.intern("T"),
        }));
        // `[T; N]` where `N` is a const parameter (index 1).
        let len_param = Const {
            kind: ConstKind::Param(ParamConst {
                index: 1,
                name: tcx.resolver.intern("N"),
            }),
            ty: usize_ty,
        };
        let arr = tcx.mk_ty(TyKind::Array(elem_param, len_param));

        let concrete_len = Const {
            kind: ConstKind::Int(5),
            ty: usize_ty,
        };
        let subst = FxHashMap::from_iter([
            (0u32, GenericArg::Ty(i32_ty)),
            (1u32, GenericArg::Const(concrete_len.clone())),
        ]);
        let result = tcx.subst_ty(arr, &subst);

        match tcx.ty_kind(result) {
            TyKind::Array(inner, len) => {
                assert_eq!(*inner, i32_ty, "array element must be substituted to i32");
                assert_eq!(
                    len.kind,
                    ConstKind::Int(5),
                    "const-parameter length must be substituted to 5"
                );
            }
            other => panic!("expected Array, got {other:?}"),
        }
    }
}
