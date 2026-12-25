//! Type checker: HIR → THIR with full inference and trait solving.
// Stylistic clippy lints suppressed crate-wide (test-noise lints).

// Plan §3.1 (ratchet, not a hard ban): type checking consumes untrusted user
// input, so `unwrap`/`expect`/`panic!` on source-derived values must become
// `Diagnostic`/Result. `#[warn]` (not `#[deny]`) surfaces the count under
// `cargo clippy` so the sweep is tracked and ratcheted per-PR without
// breaking the build.
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// Test code routinely asserts with `unwrap`/`expect`/`panic`. Keep
// the production-code opt-in strict (warn) but allow the same lints
// inside `#[cfg(test)]` modules so test helpers stay concise.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
mod check_body;
mod check_expr;
mod check_pat;
mod check_stmt;
mod coherence;
mod deref_impl;
mod env;
pub mod thir;
pub mod thir_fingerprint;
/// tyconv.
pub mod tyconv;
mod typed_body;
mod unify;
pub mod zonk;

pub use check_expr::gsx_ast_bridge;
pub use typed_body::{ResolvedTy, TypedBody, UnresolvedTy};

use rustc_hash::FxHashMap;

use glyim_core::arena::IndexVec;
use glyim_core::def_id::{
    AdtId, ConstDefId, CrateId, DefId, FnDefId, LocalDefId, StaticDefId, TraitDefId,
};
use glyim_core::interner::Name;
use glyim_core::primitives::{Abi, Mutability, Safety};
use glyim_def_map::{CrateDefMap, ModuleId, Resolver};
use glyim_diag::GlyimDiagnostic;
use glyim_hir::{ExprId, ItemId, ItemKind};
use glyim_solve::{FulfillmentCtx, InferenceTable, Obligation, ObligationCause, TraitContext};
use glyim_span::Span;
use glyim_type::{
    AdtDef, AdtKind, FieldDef, FnSig, GenericArg, ImplPolarity, MethodDef, Predicate, TraitDef,
    TraitPredicate, TraitRef, Ty, TyCtx, TyCtxMut, VariantDef,
};

#[derive(Clone, Debug)]
/// `TypeckResult`.
pub struct TypeckResult {
    /// The fully-zonked, signature-verified THIR bodies (plan M5.2): only
    /// bodies that passed [`TypedBody::try_from_body`] appear here, and MIR
    /// lowering accepts only this form. Owners whose bodies failed the
    /// check are absent — they are reported via
    /// [`TypeckResult::unresolved_ty_var_spans`] and diagnosed by the
    /// pipeline for reachable owners.
    pub typed_bodies: Vec<(LocalDefId, TypedBody)>,
    /// `Struct`.
    pub diagnostics: Vec<GlyimDiagnostic>,
    /// Evaluated values of constant definitions (Part C: const value
    /// materialization). Populated during `typeck_crate` by const-evaluating
    /// each `const` initializer; consumed by MIR lowering (via `LowerCtx::
    /// const_value`) to fold `ConstRef` into a concrete `MirConstKind`.
    pub const_values: rustc_hash::FxHashMap<ConstDefId, glyim_const_eval::ConstValue>,
    /// Resolved type of each HIR expression, keyed by the owning function's
    /// `LocalDefId` and the expression's `ExprId`. Populated during
    /// `typeck_crate` from each `FnCtxt::expr_cache` (which records the type
    /// of every checked expression) after inference variables are fully
    /// resolved. Drives downstream consumers such as LSP completion
    /// filtering (Tier 6.4).
    pub expr_types: rustc_hash::FxHashMap<LocalDefId, rustc_hash::FxHashMap<ExprId, Ty>>,
    /// Per-body list of spans whose `Ty` still carried an *unbound*
    /// `Infer(Ty(_))` after obligation fulfillment — the "type annotations
    /// needed" (rustc E0282) case. Collected here, but *not* emitted as a
    /// diagnostic: typeck processes every body in the crate including
    /// unused stdlib templates whose unbound generics are expected (they
    /// never monomorphize). The pipeline consults this map after mono
    /// discovery and emits the diagnostic only for owners that are
    /// actually reachable — a `Result::Ok(5).unwrap()` at the top level
    /// will error; the same shape inside a never-instantiated stdlib body
    /// stays silent.
    pub unresolved_ty_var_spans: rustc_hash::FxHashMap<LocalDefId, Vec<glyim_span::Span>>,
    /// HIR `BodyId` → the `LocalDefId` typeck allocated for that body's
    /// owner. The two counters are independent (HIR lowers items in
    /// source order; typeck uses its own `alloc_local_def_id`), so
    /// consumers holding a HIR `BodyId` must translate through this map
    /// before querying [`TypeckResult::expr_ty`]. Populated by
    /// `typeck_crate` from its internal `body_owner_map`.
    pub body_owners: rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId>,
}

#[derive(Clone, Debug)]
/// `Adjustment`.
pub struct Adjustment {
    /// `Struct`.
    pub kind: AdjustKind,
    /// `Struct`.
    pub target: Ty,
}

#[derive(Clone, Debug)]
/// `AdjustKind`.
pub enum AdjustKind {
    /// `Variant`.
    Deref,
    /// `Borrow`.
    Borrow(Mutability),
    /// `Variant`.
    NeverToAny,
}

/// Register a top-level `enum`/`struct` as an ADT (variants/fields + generic
/// params) so that type resolution, struct-literal typing, field access, and
/// pattern matching can find it. The HIR and the def-map use distinct
/// interners, so the local id is resolved through `def_map.interner` (plan
/// unstub-5 P5). Returns `true` if the item was an ADT and got registered.
fn adt_id_for_item(
    ctx: &mut TyCtxMut,
    def_map: &glyim_def_map::CrateDefMap,
    module_id: glyim_def_map::ModuleId,
    name: glyim_core::interner::Name,
) -> AdtId {
    // Script 124/154: if `adt_by_name` has a canonical builtin
    // (>=1000 && <2000) entry for this name, prefer it over the def-map id.
    //
    // Script 154: re-intern `name` through ctx's resolver first — `name` is
    // HIR-interned while `adt_by_name` is keyed by ctx-interned Names
    // (separate rodeos). Without re-interning, the lookup silently failed
    // for every stdlib declaration (Option, Result, Vec, ...), so Pass 1/2
    // registered their AdtDefs at the def-map LocalDefId (e.g. AdtId(9))
    // instead of the canonical builtin AdtId (1010) — leaving BOTH in
    // `adt_defs` and producing the `Adt1010 vs Adt9` mismatches.
    {
        // If the item's name matches a builtin ADT (which the standard
        // library re-declares in `.g` source), use the reserved builtin
        // AdtId instead of the def-map LocalDefId. Otherwise the same
        // logical type — `Option<T>`, `Result<T, E>`, `Vec<T>`, … — would
        // exist under two AdtIds, and unify would reject cross-references
        // as `mismatched types: AdtA vs AdtB`.
        //
        // The canonical IDs live in `glyim_type::builtin_adts::BuiltinAdt`,
        // the single source of truth shared with `register_builtin_ranges`.
        let name_str = def_map.interner.resolve(name);
        if let Some(builtin) = glyim_type::builtin_adts::BuiltinAdt::from_name(name_str) {
            return AdtId::from_usize(builtin.adt_id() as usize);
        }
    }

    // Prefer a def-map-derived id (stable across all resolution passes) when
    // the item was lowered from source. For *generated* items (e.g. the future
    // struct produced by `async fn` desugaring) that are not in the def map,
    // reuse any synthetic id already assigned to this name during an earlier
    // pass so the same type gets a single, consistent `AdtId` everywhere.
    // Without this, two `register_adt_item` passes would each mint a distinct
    // synthetic id for a generated ADT, and type resolution (which keys on the
    // `AdtId`) would never reconcile them — producing an infinite loop when
    // projecting associated types through that ADT.
    // Prefer the item's *own defining module* (`module_id`) first: a `use`
    // re-export (e.g. `mod fs` does `use io::{ErrorKind}`) creates a *second*
    // def-map entry with a different `AdtId` (35) than the definition in `mod
    // io` (63). A blind `find_map` over all modules would return the re-export's
    // id (whichever module is first in iteration order) and split one logical
    // type across two ids. Checking the defining module first yields the real
    // definition's stable id. Only if it is absent there (a cross-module
    // reference from a module that does not itself define or re-export the
    // type) do we search every module's scope, then `adt_id_by_name`, then mint
    // a synthetic id.
    if let Some(l) = def_map
        .modules
        .get(module_id)
        .and_then(|m| m.scope.types.get(&name))
        .map(|(id, _, _)| *id)
    {
        return AdtId::from_usize(l.index());
    }
    if let Some(l) = (0..def_map.modules.len())
        .find_map(|i| {
            def_map.modules[glyim_def_map::ModuleId::from_usize(i)]
                .scope
                .types
                .get(&name)
        })
        .map(|(id, _, _)| *id)
    {
        return AdtId::from_usize(l.index());
    }
    if let Some(existing) = ctx.adt_id_by_name(name) {
        return existing;
    }
    {
        let id = ctx.next_synthetic_adt_id();
        if std::env::var("GLYIM_DBG_SYNTH").is_ok() {
            eprintln!("[SYNTH] name={name:?} synthetic_id={id:?} module={module_id:?}");
        }
        id
    }
}

fn register_adt_item(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    item: &glyim_hir::Item,
    module_id: glyim_def_map::ModuleId,
) -> bool {
    match &item.kind {
        glyim_hir::ItemKind::Enum(enum_item) => {
            let adt_id = adt_id_for_item(ctx, def_map, module_id, item.name);
            {
                // The enum's own generic params (e.g. `T` in `Poll<T>`) must be
                // in scope when resolving variant field types, so `Ready(T)`
                // yields a `TyKind::Param` rather than an `unresolved type`.
                let param_map = tyconv::build_param_tys(ctx, &enum_item.generic_params);
                let mut variants = Vec::new();
                for variant in &enum_item.variants {
                    let mut fields = IndexVec::new();
                    for field in &variant.fields {
                        let field_ty = tyconv::resolve_type_ref(
                            ctx,
                            infer,
                            def_map,
                            diagnostics,
                            &field.ty,
                            &param_map,
                            field.span,
                        );
                        fields.push(FieldDef {
                            name: field.name,
                            ty: field_ty,
                        });
                    }
                    // Plan §5.1 / §5.2: carry the variant's declared syntax
                    // style so the LSP can synthesize an arity-correct match
                    // arm and the diagnostic can carry structured shape.
                    let style = match variant.kind {
                        glyim_core::primitives::StructKind::Record => {
                            glyim_type::adt_def::VariantStyle::Struct
                        }
                        glyim_core::primitives::StructKind::Tuple => {
                            glyim_type::adt_def::VariantStyle::Tuple
                        }
                        glyim_core::primitives::StructKind::Unit => {
                            glyim_type::adt_def::VariantStyle::Unit
                        }
                    };
                    variants.push(VariantDef {
                        name: variant.name,
                        fields,
                        style,
                    });
                }
                ctx.register_adt_with_name(
                    item.name,
                    adt_id,
                    AdtDef {
                        kind: AdtKind::Enum,
                        fields: IndexVec::new(),
                        variants,
                        generic_params: enum_item
                            .generic_params
                            .iter()
                            .filter(|p| matches!(p.kind, glyim_hir::GenericParamKind::Type { .. }))
                            .map(|p| p.name)
                            .collect(),
                    },
                );
            }
            true
        }
        glyim_hir::ItemKind::Struct(struct_item) => {
            let adt_id = adt_id_for_item(ctx, def_map, module_id, item.name);
            {
                let param_map = tyconv::build_param_tys(ctx, &struct_item.generic_params);
                let mut fields = IndexVec::new();
                for field in &struct_item.fields {
                    let field_ty = tyconv::resolve_type_ref(
                        ctx,
                        infer,
                        def_map,
                        diagnostics,
                        &field.ty,
                        &param_map,
                        field.span,
                    );
                    fields.push(FieldDef {
                        name: field.name,
                        ty: field_ty,
                    });
                }
                ctx.register_adt_with_name(
                    item.name,
                    adt_id,
                    AdtDef {
                        kind: AdtKind::Struct,
                        fields,
                        variants: Vec::new(),
                        generic_params: struct_item
                            .generic_params
                            .iter()
                            .filter(|p| matches!(p.kind, glyim_hir::GenericParamKind::Type { .. }))
                            .map(|p| p.name)
                            .collect(),
                    },
                );
            }
            true
        }
        _ => false,
    }
}

/// Script 139: given a def-map `LocalDefId` that names an enum, return the
/// canonical (adt_defs-backed) `AdtId` for it. The stdlib declares
/// `enum Option<T>` in `option.g`, giving it a def-map `LocalDefId`
/// (e.g. `LocalDefId(9)`); but `register_builtin_ranges` ALSO registers
/// `Option` at the canonical builtin `AdtId` 1010. `variant_map` records the
/// def-map id, so a raw `AdtId::from_raw(enum_local.to_raw())` produces a
///
/// Strategy: reverse-lookup the name by scanning every module's `types`
/// namespace for a `LocalDefId` equal to `enum_local`, then look up that
/// name in `ctx.adt_by_name` and return the canonical id if it has an
/// `AdtDef`.
fn canonical_enum_adt_id(
    ctx: &glyim_type::TyCtxMut,
    def_map: &glyim_def_map::CrateDefMap,
    enum_local: glyim_core::def_id::LocalDefId,
) -> glyim_core::def_id::AdtId {
    let from_defmap = glyim_core::def_id::AdtId::from_usize(enum_local.index());
    if ctx.adt_def(from_defmap).is_some() {
        return from_defmap;
    }
    // The stdlib declares `enum Option<T>` in option.g, giving it a def-map
    // LocalDefId (e.g. LocalDefId(9)); but `register_builtin_ranges` ALSO
    // registers `Option` at the canonical builtin AdtId 1010. `variant_map`
    // records the def-map id, so a raw `AdtId::from_raw(enum_local.to_raw())`
    // produces a phantom AdtId that never unifies with the real definition.
    //
    // Strategy: scan every module's types namespace for a LocalDefId equal to
    // `enum_local`, recover the name string, **re-intern it through ctx's
    // resolver** (the def-map and ctx use separate Name interns), then look up
    // the canonical AdtId via `ctx.adt_id_by_name`.
    for module in def_map.modules.iter() {
        for (name, (id, _vis, _span)) in &module.scope.types {
            if *id == enum_local {
                let name_str = def_map.interner.resolve(*name).to_string();
                let ctx_name = ctx.resolver().intern(&name_str);
                if let Some(canonical) = ctx.adt_id_by_name(ctx_name) {
                    if ctx.adt_def(canonical).is_some() {
                        return canonical;
                    }
                }
                return from_defmap;
            }
        }
    }
    from_defmap
}

#[tracing::instrument(level = "info", skip(ctx, solver))]
/// `typeck_crate`.
pub fn typeck_crate(
    mut ctx: TyCtxMut,
    def_map: &glyim_def_map::CrateDefMap,
    hir: &glyim_hir::CrateHir,
    solver: &mut dyn glyim_solve::TraitSolver,
) -> (TyCtx, TypeckResult) {
    let mut diagnostics = Vec::new();
    let mut infer = InferenceTable::new();
    let mut all_obligations: Vec<Obligation> = Vec::new();
    let trait_ctx = TraitContext::new();
    let mut thir_bodies: Vec<(LocalDefId, thir::Body)> = Vec::new();
    let mut all_expr_types: rustc_hash::FxHashMap<LocalDefId, rustc_hash::FxHashMap<ExprId, Ty>> =
        rustc_hash::FxHashMap::default();
    let mut all_const_values: rustc_hash::FxHashMap<ConstDefId, glyim_const_eval::ConstValue> =
        rustc_hash::FxHashMap::default();

    // Maps each impl-method `BodyId` (assigned by the HIR def-counter) to the
    // `LocalDefId` typeck allocates for that method's MIR body. The two
    // counters are independent (HIR lowers all items in source order; typeck
    // uses its own `alloc_local_def_id`), so resolving a trait method to its
    // concrete impl function must translate through this map to hit the MIR
    // body key actually stored during monomorphization.
    let mut body_owner_map: rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId> =
        rustc_hash::FxHashMap::default();

    let local_krate = def_map.krate;

    // Seed *above* the def-map's id range. Impl-method bodies (checked
    // here) allocate fresh `LocalDefId`s; if the counter starts at 0 it
    // collides with the def-map's ids — an impl method that got id 51
    // previously overwrote `io::copy`'s `FnSig` (also id 51), making
    // `io::copy(..)` type as `Adt63` (OpenOptions).
    let mut next_local_def_id: usize = def_map.max_local_def_id;

    // any trait/impl/function type resolution. The coherence pass and the
    // signature-resolution loops below resolve types that reference these ADTs
    // (`Poll<...>` in a trait method return type, `AddOne { .. }` in a body),
    // so the ADTs must already be in `TyCtxMut`; otherwise `Poll`/`AddOne`-
    // style types are reported unresolved. Registration is idempotent, so the
    // later `register_adt` calls in `check_fn_items_in_module` are harmless.

    // Pass 1: register every ADT's name -> id BEFORE resolving any field
    // types. The async state-machine desugar emits a `FooState` enum whose
    // variant field types reference *other* generated ADTs (e.g.
    // `S0 { fut0: depFuture }`), and those referenced ADTs may be registered
    // LATER in `hir.items` iteration order. Resolving field types eagerly
    // (the old single-pass behaviour) turns such forward references into
    // `<error>` types and cascades into "no method `poll`" diagnostics.
    // Allocating every ADT id up front (with a placeholder def) lets the
    // field-type resolution in pass 2 see all ADTs regardless of order.
    for (_item_id, item) in hir.items.iter_enumerated() {
        // Seed the placeholder with the item's *arity* (its generic-param
        // count), even though fields/variants stay empty until pass 2.
        // Forward references in field types are resolved during pass 2 in
        // item order, so `struct Arc<T> { ptr: *const ArcInner<T> }` (whose
        // field type mentions `ArcInner`, defined LATER in the same module)
        // resolves `ArcInner<T>` before `ArcInner`'s own pass-2 registration
        // has run. With an empty `generic_params` here, `adt_generic_arity`
        // returned 0 and the reference reported
        // "generic type `ArcInner` expects 0 type argument(s), found 1".
        // Seeding arity up front keeps forward references accurate.
        // Script 115: register struct/enum generic-param bounds BEFORE
        // the field-type resolution below (Pass 2). `struct Map<I: Iterator>
        // { f: fn(I::Item) -> B }` needs `param_bounds_for(I)` to know
        // which trait declares `Item` when `I::Item` is resolved in the
        // field type. Without this, `I::Item` reports "unresolved type".
        match &item.kind {
            glyim_hir::ItemKind::Struct(s_item) => {
                for gp in &s_item.generic_params {
                    if let glyim_hir::GenericParamKind::Type { bounds, .. } = &gp.kind {
                        for bound in bounds {
                            if let glyim_hir::TypeRef::Path(p) = bound {
                                if let Some(name) = p.as_name() {
                                    if let Some(local) =
                                        tyconv::resolve_path_to_local_def_id(&ctx, def_map, p)
                                    {
                                        let tid = TraitDefId::from_usize(local.index());
                                        ctx.param_bounds
                                            .entry(gp.name)
                                            .or_default()
                                            .push((name, tid));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            glyim_hir::ItemKind::Enum(e_item) => {
                for gp in &e_item.generic_params {
                    if let glyim_hir::GenericParamKind::Type { bounds, .. } = &gp.kind {
                        for bound in bounds {
                            if let glyim_hir::TypeRef::Path(p) = bound {
                                if let Some(name) = p.as_name() {
                                    if let Some(local) =
                                        tyconv::resolve_path_to_local_def_id(&ctx, def_map, p)
                                    {
                                        let tid = TraitDefId::from_usize(local.index());
                                        ctx.param_bounds
                                            .entry(gp.name)
                                            .or_default()
                                            .push((name, tid));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        let (adt_kind, generic_params): (glyim_type::adt_def::AdtKind, Vec<Name>) = match &item.kind
        {
            glyim_hir::ItemKind::Enum(e) => (
                glyim_type::adt_def::AdtKind::Enum,
                e.generic_params
                    .iter()
                    .filter(|p| matches!(p.kind, glyim_hir::GenericParamKind::Type { .. }))
                    .map(|p| p.name)
                    .collect(),
            ),
            glyim_hir::ItemKind::Struct(s) => (
                glyim_type::adt_def::AdtKind::Struct,
                s.generic_params
                    .iter()
                    .filter(|p| matches!(p.kind, glyim_hir::GenericParamKind::Type { .. }))
                    .map(|p| p.name)
                    .collect(),
            ),
            _ => continue,
        };
        let adt_id = adt_id_for_item(&mut ctx, def_map, def_map.root, item.name);
        if std::env::var("GLYIM_DBG_ADT_REG").is_ok() {
            eprintln!(
                "[ADT_REG_P1] name={:?} id={:?} params={:?}",
                item.name, adt_id, generic_params
            );
        }
        ctx.register_adt_with_name(
            item.name,
            adt_id,
            glyim_type::adt_def::AdtDef {
                kind: adt_kind,
                fields: IndexVec::new(),
                variants: Vec::new(),
                generic_params,
            },
        );
    }
    // Pass 2: now that every ADT name -> id is known, register the full
    // definitions (resolving variant/field types, which may reference other
    // ADTs forward or backward).
    for (_item_id, item) in hir.items.iter_enumerated() {
        register_adt_item(
            &mut ctx,
            &mut infer,
            def_map,
            &mut diagnostics,
            item,
            def_map.root,
        );
    }
    // Const pre-registration pass (Script 60): register every const's
    // declared type BEFORE any body checking runs. Without this, bodies in
    // other modules that reference a const (`GLOBAL.alloc(...)` in boxed.g,
    // rc.g, raw_vec.g) hit `check_path` -> `const_ty(ConstDefId)` and find
    // nothing, because `check_fn_items_in_module`'s ItemKind::Const branch
    // only runs during body-checking — which happens *after* the bodies that
    // reference the const. Mirroring the ADT Pass 1 pattern: walk all const
    // items recursively through ItemKind::Mod, resolve their declared type in
    // their own module scope, and register it in TyCtx. Evaluation of the
    // const's value is still deferred to the existing branch below.
    {
        fn visit_consts<F>(
            hir: &glyim_hir::CrateHir,
            items: &[ItemId],
            def_map: &glyim_def_map::CrateDefMap,
            module_id: ModuleId,
            visit: &mut F,
        ) where
            F: FnMut(&glyim_hir::Item, ModuleId),
        {
            for item_id in items {
                let Some(item) = hir.items.get(*item_id) else {
                    continue;
                };
                match &item.kind {
                    ItemKind::Mod(m) => {
                        let child_mod = def_map.modules[module_id]
                            .children
                            .iter()
                            .find(|(n, _)| *n == item.name)
                            .map_or(module_id, |(_, id)| *id);
                        visit_consts(hir, &m.children, def_map, child_mod, visit);
                    }
                    ItemKind::Const(_) | ItemKind::Static(_) => visit(item, module_id),
                    _ => {}
                }
            }
        }

        let mut child_set: rustc_hash::FxHashSet<ItemId> = rustc_hash::FxHashSet::default();
        for (_id, item) in hir.items.iter_enumerated() {
            if let ItemKind::Mod(m) = &item.kind {
                for c in &m.children {
                    child_set.insert(*c);
                }
            }
        }
        let top_level_ids: Vec<ItemId> = hir
            .items
            .iter_enumerated()
            .filter(|(id, _)| !child_set.contains(id))
            .map(|(id, _)| id)
            .collect();

        let mut register_const_type = |item: &glyim_hir::Item, module_id: ModuleId| {
            match &item.kind {
                ItemKind::Const(c) => {
                    let const_def_id = match def_map.modules[module_id].scope.values.get(&item.name)
                    {
                        Some((id, _, _)) => ConstDefId::from_usize(id.index()),
                        None => return, // unregistered — later branch handles it
                    };
                    let empty_params: FxHashMap<Name, Ty> = FxHashMap::default();
                    let mut local_diags = Vec::new();
                    let const_ty = tyconv::resolve_type_ref(
                        &mut ctx,
                        &mut infer,
                        def_map,
                        &mut local_diags,
                        &c.ty,
                        &empty_params,
                        item.span,
                    );
                    ctx.register_const_ty(const_def_id, const_ty);
                }
                ItemKind::Static(s) => {
                    // Register the static's value type so `check_path` can
                    // resolve a bare static path to `StaticRef`.
                    let static_def_id =
                        match def_map.modules[module_id].scope.values.get(&item.name) {
                            Some((id, _, _)) => StaticDefId::from_usize(id.index()),
                            None => return,
                        };
                    let empty_params: FxHashMap<Name, Ty> = FxHashMap::default();
                    let mut local_diags = Vec::new();
                    let static_ty = tyconv::resolve_type_ref(
                        &mut ctx,
                        &mut infer,
                        def_map,
                        &mut local_diags,
                        &s.ty,
                        &empty_params,
                        item.span,
                    );
                    ctx.register_static_ty(static_def_id, static_ty);
                    ctx.register_static_is_mut(static_def_id, s.is_mut);
                    // Also alias into `const_tys` under the same raw id
                    // so `PipelineLowerCtx::const_value` can recover the
                    // type (it does `const_ty(def_id)` for the alias).
                    ctx.register_const_ty(ConstDefId::from_usize(static_def_id.index()), static_ty);
                }
                _ => {}
            }
        };
        visit_consts(
            hir,
            &top_level_ids,
            def_map,
            def_map.root,
            &mut register_const_type,
        );
    }

    // 1. Coherence pass
    let mut coherence = coherence::CoherenceChecker::new(def_map);

    for (_item_id, item) in hir.items.iter_enumerated() {
        if let ItemKind::Trait(trait_item) = &item.kind {
            // Register the trait definition on the type context so that
            // `resolve_path_to_trait_def_id` (and other trait-namespace
            // lookups) can confirm a path names a *trait* rather than an ADT
            // or module. Method `fn_def_id`s are not tracked at the trait
            // level here (dispatch resolves to the concrete impl method), so
            // they stay `None`.
            let trait_path = glyim_hir::Path {
                segments: vec![glyim_hir::PathSegment {
                    name: item.name,
                    generic_args: None,
                }],
                kind: glyim_core::path::PathKind::Plain,
            };
            if let Some(local) = tyconv::resolve_path_to_local_def_id(&ctx, def_map, &trait_path) {
                let trait_def_id = TraitDefId::from_usize(local.index());
                let methods = trait_item
                    .methods
                    .iter()
                    .map(|m| {
                        // GAP-0015: record the declared self kind in
                        // `sig.inputs[0]` (a `Ref` type for `&self`/
                        // `&mut self`, `Ty::UNKNOWN` for by-value self,
                        // absent for associated functions). MIR lowering
                        // of generic-bound `DynamicCall`s consults it to
                        // tell a by-value receiver (a move) from a
                        // borrowed one; the remaining inputs stay stubbed.
                        // A present first param is the receiver: `&`/
                        // `&mut` type refs record a reference type; a
                        // bare `self` (no type ref) or any other type
                        // records the owned marker.
                        let self_ty = m.params.first().map(|p| match p.ty.as_ref() {
                            Some(glyim_hir::TypeRef::Ref { mutability, .. }) => {
                                ctx.mk_ref(glyim_type::Region::Erased, Ty::UNKNOWN, *mutability)
                            }
                            _ => Ty::UNKNOWN,
                        });
                        let inputs = match self_ty {
                            Some(t) => ctx.intern_substitution(vec![GenericArg::Ty(t)]),
                            None => ctx.intern_substitution(vec![]),
                        };
                        MethodDef {
                            name: m.name,
                            sig: FnSig {
                                inputs,
                                output: Ty::UNIT,
                                c_variadic: false,
                                unsafety: Safety::Safe,
                                abi: Abi::Glyim,
                            },
                            fn_def_id: None,
                            // T178-PATCHED [TCK-28]: surface the method's
                            // declared generic-parameter list so the
                            // object-safety check rejects generic methods on
                            // `dyn Trait`.
                            has_generic_params: !m.generic_params.is_empty(),
                        }
                    })
                    .collect();
                ctx.register_trait_def(
                    trait_def_id,
                    TraitDef {
                        name: item.name,
                        methods,
                        associated_types: trait_item
                            .associated_types
                            .iter()
                            .map(|a| a.name)
                            .collect(),
                    },
                );
            }
        }
    }

    for (_item_id, item) in hir.items.iter_enumerated() {
        if let ItemKind::Impl(impl_item) = &item.kind {
            let span = item.span;
            let header = tyconv::resolve_impl_header(
                &mut ctx,
                &mut infer,
                def_map,
                &mut diagnostics,
                impl_item,
                span,
            );

            // Plan unstub-5 P5: register the impl's associated-type definitions
            // into the projection table so `Self::Output` / `Type::Output` can
            // later be resolved to their defining type.
            // Script 75: register this impl's generic-param bounds
            // BEFORE the pass below resolves any associated-type defaults or
            // method signatures. The typeck_crate pre-pass (this loop) runs
            // before `check_fn_items_in_module`'s impl branch (Script 72),
            // and the backtrace from Script 73 confirmed the first
            // `I::Item` resolution happens here — `resolve_type_ref ->
            // typeck_crate`. Without bounds at this point,
            // `param_bounds_for(I)` returns None on that pass and the
            // projection can't be built.
            for gp in &impl_item.generic_params {
                if let glyim_hir::GenericParamKind::Type { bounds, .. } = &gp.kind {
                    for bound in bounds {
                        if let glyim_hir::TypeRef::Path(p) = bound {
                            if let Some(name) = p.as_name() {
                                if let Some(local) =
                                    tyconv::resolve_path_to_local_def_id(&ctx, def_map, p)
                                {
                                    let tid = TraitDefId::from_usize(local.index());
                                    ctx.param_bounds
                                        .entry(gp.name)
                                        .or_default()
                                        .push((name, tid));
                                }
                            }
                        }
                    }
                }
            }
            if let (Some(trait_def_id), self_ty) = (header.trait_def_id, header.self_ty) {
                let param_map = tyconv::build_param_tys(&mut ctx, &impl_item.generic_params);
                let mut assoc_types = Vec::new();
                for at in &impl_item.associated_types {
                    if let Some(default_ty) = at.default.as_ref() {
                        let ty = tyconv::resolve_type_ref(
                            &mut ctx,
                            &mut infer,
                            def_map,
                            &mut diagnostics,
                            default_ty,
                            &param_map,
                            span,
                        );
                        assoc_types.push((at.name, ty));
                    }
                }
                if !assoc_types.is_empty() {
                    ctx.register_impl_assoc_types(self_ty, trait_def_id, assoc_types);
                }
            }

            if let Err(mut cohesion_diags) =
                coherence.check_and_register(header, &mut ctx, &mut infer)
            {
                diagnostics.append(&mut cohesion_diags);
            }
        }
    }

    // Phase 5 (GLYIM_DESTUB_PLAN): populate the `Deref` impl registry from real
    // `impl Deref for …` items so autoderef (`TyCtx::deref_ty`, consulted by
    // `resolve_method_call`) can step through user `Deref` impls for ADT
    // receivers (Box/Rc/Vec/etc.). Must run before method resolution consumes
    // the registry in the body-checking pass below.
    deref_impl::populate_deref_registry(&mut ctx, hir, def_map, &mut infer, &mut diagnostics);

    // 1b. Plan unstub-5 P5: populate `ctx.param_bounds` (param name → bound
    // trait def ids) from every function's / impl's generic params and
    // where-clauses. This lets associated-type projection (`F::Output`) and
    // method dispatch on a generic receiver (`f.poll()`) locate the bound
    // trait without a full trait solver. Name-keyed and crate-wide; parameter
    // names are interned and unique within a function.
    {
        let register_bounds =
            |ctx: &mut TyCtxMut,
             params: &[glyim_hir::GenericParam],
             where_clauses: &[glyim_hir::where_clause::WhereClause]| {
                for gp in params {
                    if let glyim_hir::GenericParamKind::Type { bounds, .. } = &gp.kind {
                        for bound in bounds {
                            // A higher-ranked inline bound `F: for<'a> Fn(..)`
                            // carries the same shape as its inner type; the
                            // binder lifetimes are erased by type conversion.
                            let bound = match bound {
                                glyim_hir::TypeRef::For { inner, .. } => inner.as_ref(),
                                b => b,
                            };
                            match bound {
                                glyim_hir::TypeRef::Path(p) => {
                                    if let Some(name) = p.as_name() {
                                        if let Some(local) =
                                            tyconv::resolve_path_to_local_def_id(ctx, def_map, p)
                                        {
                                            let tid = TraitDefId::from_usize(local.index());
                                            ctx.param_bounds
                                                .entry(gp.name)
                                                .or_default()
                                                .push((name, tid));
                                        }
                                    }
                                }
                                glyim_hir::TypeRef::Fn { params: fp, ret } => {
                                    // Parenthesized `Fn`-trait bound
                                    // (`F: FnOnce() -> i32`). Record the bound's
                                    // shape so `Expr::Call` can type `f()` on the
                                    // param; there is no `FnDefId` for a trait
                                    // bound. `gp.span` is the type parameter's
                                    // own span (the closure has no `item`).
                                    let empty: rustc_hash::FxHashMap<Name, Ty> =
                                        rustc_hash::FxHashMap::default();
                                    let mut infer = glyim_solve::InferenceTable::new();
                                    let mut diags = Vec::new();
                                    let mut inputs: Vec<glyim_type::GenericArg> = Vec::new();
                                    for pt in fp {
                                        let t = tyconv::resolve_type_ref(
                                            ctx, &mut infer, def_map, &mut diags, pt, &empty,
                                            gp.span,
                                        );
                                        inputs.push(glyim_type::GenericArg::Ty(t));
                                    }
                                    let output = match ret {
                                        Some(r) => tyconv::resolve_type_ref(
                                            ctx, &mut infer, def_map, &mut diags, r, &empty,
                                            gp.span,
                                        ),
                                        None => Ty::UNIT,
                                    };
                                    let inputs = ctx.intern_substitution(inputs);
                                    ctx.register_fn_trait_sig(
                                        gp.name,
                                        glyim_type::FnSig {
                                            inputs,
                                            output,
                                            c_variadic: false,
                                            unsafety: Safety::Safe,
                                            abi: Abi::Glyim,
                                        },
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                }
                for wc in where_clauses {
                    let wc_ty_name = match &wc.ty {
                        glyim_hir::TypeRef::Path(p) => p.as_name(),
                        _ => None,
                    };
                    if let Some(pname) = wc_ty_name {
                        for bound in &wc.bounds {
                            // Parenthesized Fn bound in a where-clause
                            // (`where F: FnOnce() -> T`): register a callable
                            // sig under the bounded param, same as an inline
                            // `F: FnOnce() -> T` bound. Without this, `f()` on a
                            // where-bound param reports "call to non-function".
                            if let Some(glyim_hir::TypeRef::Fn { params: fp, ret }) =
                                &bound.fn_shape
                            {
                                let empty: rustc_hash::FxHashMap<Name, Ty> =
                                    rustc_hash::FxHashMap::default();
                                let mut infer = glyim_solve::InferenceTable::new();
                                let mut diags = Vec::new();
                                let mut inputs: Vec<glyim_type::GenericArg> = Vec::new();
                                for pt in fp {
                                    let t = tyconv::resolve_type_ref(
                                        ctx, &mut infer, def_map, &mut diags, pt, &empty,
                                        bound.span,
                                    );
                                    inputs.push(glyim_type::GenericArg::Ty(t));
                                }
                                let output = match ret {
                                    Some(r) => tyconv::resolve_type_ref(
                                        ctx, &mut infer, def_map, &mut diags, r, &empty, bound.span,
                                    ),
                                    None => Ty::UNIT,
                                };
                                let inputs = ctx.intern_substitution(inputs);
                                ctx.register_fn_trait_sig(
                                    pname,
                                    glyim_type::FnSig {
                                        inputs,
                                        output,
                                        c_variadic: false,
                                        unsafety: Safety::Safe,
                                        abi: Abi::Glyim,
                                    },
                                );
                                continue;
                            }
                            let p = &bound.trait_path;
                            if let Some(local) =
                                tyconv::resolve_path_to_local_def_id(ctx, def_map, p)
                            {
                                let tid = TraitDefId::from_usize(local.index());
                                // `param_bounds` stores `(trait_name, tid)`
                                // (see the `TyCtxMut::param_bounds` doc): the
                                // generic-receiver dispatch in `check_expr`
                                // matches `bound_name` against the trait
                                // *item's* name. This previously pushed
                                // `(pname, tid)` — the bounded type param's
                                // name (`T`) instead of the trait's (`Clone`)
                                // — so where-bound method/`T::assoc` dispatch
                                // never matched its trait item.
                                let trait_name =
                                    p.segments.last().map(|seg| seg.name).unwrap_or(pname);
                                ctx.param_bounds
                                    .entry(pname)
                                    .or_default()
                                    .push((trait_name, tid));
                            }
                        }
                    }
                }
            };
        for (_item_id, item) in hir.items.iter_enumerated() {
            match &item.kind {
                ItemKind::Fn(f) => {
                    register_bounds(&mut ctx, &f.generic_params, &f.where_clauses);
                }
                ItemKind::Trait(trait_item) => {
                    // Register `Self: <trait>` so a trait's *default* method
                    // bodies can resolve `self.method(..)` calls via the
                    // generic-receiver dispatch path (which consults
                    // `param_bounds`). Without it, `self.write(..)` inside
                    // `Write::write_all`'s default falls through to "no method".
                    let trait_path = glyim_hir::Path {
                        segments: vec![glyim_hir::PathSegment {
                            name: item.name,
                            generic_args: None,
                        }],
                        kind: glyim_core::path::PathKind::Plain,
                    };
                    if let Some(local) =
                        tyconv::resolve_path_to_local_def_id(&ctx, def_map, &trait_path)
                    {
                        let tid = TraitDefId::from_usize(local.index());
                        let self_name = ctx.resolver().intern("Self");
                        ctx.param_bounds
                            .entry(self_name)
                            .or_default()
                            .push((item.name, tid));
                    }
                    register_bounds(&mut ctx, &trait_item.generic_params, &[]);
                }
                ItemKind::Impl(impl_item) => {
                    register_bounds(
                        &mut ctx,
                        &impl_item.generic_params,
                        &impl_item.where_clauses,
                    );
                    // Also register each *method's* own generic params. A
                    // method-level bound (`impl str { fn parse<T: FromStr>.. }`)
                    // is not part of the impl's params, and without this the
                    // bound is invisible to `param_bounds_for` — so a
                    // `T::from_str(s)` call inside the method body reports
                    // "unresolved value path".
                    for m in &impl_item.methods {
                        register_bounds(&mut ctx, &m.generic_params, &m.where_clauses);
                    }
                }
                _ => {}
            }
        }
    }

    // 1c. Higher-ranked trait bound pass: validate that every lifetime a
    // `for<'a>`-bound signature mentions is actually bound (by the binder
    // itself or an enclosing item lifetime parameter). This is the type-level
    // half of HRTB wiring; the function shape/bounds above were registered for
    // the solver, and this pass turns an out-of-scope lifetime into T0001
    // instead of silently accepting it.
    check_hrtb_lifetimes(&ctx, hir, &mut diagnostics);

    // 2. Body checking pass
    // Gather ItemIds that are children of a ModItem so the flat pass skips
    // them — they are handled by the recursive fn walker below, which tracks
    // the def-map module context for correct LocalDefId alignment.
    let mut child_set: rustc_hash::FxHashSet<ItemId> = rustc_hash::FxHashSet::default();
    for (_id, item) in hir.items.iter_enumerated() {
        if let ItemKind::Mod(m) = &item.kind {
            for c in &m.children {
                child_set.insert(*c);
            }
        }
    }

    // LANG-SYN-NESTED-FN: allocate nested-fn ids and register their sigs
    // first. Nested fns have no def-map entry, so the generic passes
    // below (which fall back to the HIR `item.id`) must skip them — that
    // fallback id can collide with a def-map id and overwrite a real
    // fn's signature. `check_fn_items_in_module` later re-registers each
    // nested sig under the id allocated here (via `body_owner_map`).
    pre_allocate_nested_fn_ids(
        &mut ctx,
        &mut infer,
        def_map,
        &mut diagnostics,
        hir,
        &mut next_local_def_id,
        &mut body_owner_map,
    );

    // Pre-register the signatures of every top-level function under the
    // def-map's `LocalDefId` *before* the body-checking main loop below. The
    // main loop type-checks `impl` method bodies (e.g. the desugared `poll`
    // methods), and those bodies can reference top-level functions — in
    // particular a desugared `async fn` wrapper such as `ready` when another
    // async fn (`one_step`) awaits it. `check_fn_items_in_module` already
    // registers these signatures, but it runs *after* the main loop, so a
    // poll body that calls such a wrapper resolves it to an unregistered
    // value and cascades into spurious "enum-variant value paths are not yet
    // supported" / `<error>` errors. Registering first keeps value-namespace
    // resolution order-independent (a single-`async fn` payload happens to
    // work only because its poll body references no top-level function). The
    // registration here is idempotent with the later `check_fn_items_in_module`
    // pass.
    for (_item_id, item) in hir.items.iter_enumerated() {
        if child_set.contains(&_item_id) {
            continue;
        }
        if let ItemKind::Fn(f) = &item.kind {
            if nested_fn_info(&ctx, item).is_some() {
                continue; // nested fns: sig registered by pre_allocate_nested_fn_ids
            }
            // CRITICAL: the `FnDefId` we register the signature under MUST
            // match the id `check_path` produces when a later call site
            // resolves this function by name. `check_path` walks the def-map
            // resolver (`resolve_path_to_local_def_id`); a direct
            // `scope.values.get(&item.name)` lookup can miss generated/async
            // items because `item.name` lives in the HIR interner while the
            // scope keys live in the def-map interner, and the `item.id`
            // fallback then mints a *different* `LocalDefId`. That mismatch
            // leaves the real fn-sig registered under the wrong id while the
            // call site reads an unrelated fn-sig (a classic "returns
            // `Poll<?ty>` instead of the future struct" miscompile). Use the
            // same resolver path so the two ids agree.
            let local_def_id = {
                let resolver = Resolver::new(&def_map.modules, def_map.root, def_map.root);
                let core_path = glyim_core::Path {
                    segments: vec![glyim_core::PathSegment {
                        name: item.name,
                        generic_args: None,
                    }],
                    kind: glyim_core::path::PathKind::Plain,
                };
                resolver
                    .resolve_path(&core_path)
                    .values
                    .map_or_else(|| LocalDefId::from_usize(item.id.index()), |(id, _)| id)
            };
            let sig = tyconv::resolve_fn_sig(
                &mut ctx,
                &mut infer,
                def_map,
                &mut diagnostics,
                &f.params,
                &f.return_ty,
                &f.generic_params,
                item.span,
                None,
            );
            let inputs =
                ctx.intern_substitution(sig.param_tys.iter().map(|t| GenericArg::Ty(*t)).collect());
            ctx.register_fn_sig(
                FnDefId::from_usize(local_def_id.index()),
                FnSig {
                    inputs,
                    output: sig.return_ty,
                    c_variadic: false,
                    unsafety: Safety::Safe,
                    abi: abi_from_name(f.abi, &ctx),
                },
            );
        }
    }

    // Recursively pre-register function signatures in ALL nested modules
    // (not just top-level). Without this, a body checked by the walker
    // below can call a function defined in another module (or later in the
    // same module) whose `FnSig` is not yet registered, producing spurious
    // "enum-variant value paths are not yet supported" / "unresolved name"
    // diagnostics. Verified cases: `thread::current_id` (thread.g) called
    // from `fs.g`; `split_host_port` (net.g:526) used at net.g:152.
    // Mirrors the walker's traversal so the same `LocalDefId` keys are
    // used and the walker's own registration is an idempotent overwrite.
    {
        let pre_ids: Vec<ItemId> = hir
            .items
            .iter_enumerated()
            .filter(|(id, _)| !child_set.contains(id))
            .map(|(id, _)| id)
            .collect();
        pre_register_fn_sigs_in_module(
            &mut ctx,
            &mut infer,
            def_map,
            &mut diagnostics,
            hir,
            &pre_ids,
            def_map.root,
        );
    }

    for (item_id, item) in hir.items.iter_enumerated() {
        if child_set.contains(&item_id) {
            continue;
        }

        match &item.kind {
            ItemKind::Fn(_) => {}

            ItemKind::Impl(_) => {
                // Impl method bodies are exclusively checked by the module-
                // aware walker (`check_fn_items_in_module`, its own
                // `ItemKind::Impl` arm), which tracks the declaring module so
                // `check_body` resolves paths against the right scope. Checking
                // them *here as well* (the pre-walker behaviour) type-checked
                // every impl body twice — doubling `thir_bodies` (the
                // `v03_t03` test's "Expected two method bodies" saw 4) and
                // duplicating any body diagnostics. Signature registration for
                // cross-module call resolution is handled by the
                // `pre_register_fn_sigs_in_module` pass above; nothing is lost
                // by no-op'ing this arm.
            }

            _ => {}
        }
    }

    // Function definitions (top-level and nested in `mod`) are registered
    // under the def-map's LocalDefId so value-namespace path resolution lines
    // up with the id `check_path` derives from the def map.
    let top_level_ids: Vec<ItemId> = hir
        .items
        .iter_enumerated()
        .filter(|(id, _)| !child_set.contains(id))
        .map(|(id, _)| id)
        .collect();
    // Pre-allocate impl-method ids (and register their sigs) so that
    // `check_path`'s `Type::method` resolution can find callees whose impl
    // blocks appear later in source order than the body being checked.
    pre_allocate_impl_method_ids(
        &mut ctx,
        &mut infer,
        def_map,
        hir,
        &top_level_ids,
        def_map.root,
        &mut next_local_def_id,
        &mut body_owner_map,
    );

    check_fn_items_in_module(
        &mut ctx,
        &mut infer,
        def_map,
        &mut diagnostics,
        &mut all_obligations,
        hir,
        local_krate,
        &trait_ctx,
        &mut all_expr_types,
        &mut thir_bodies,
        &mut all_const_values,
        &top_level_ids,
        def_map.root,
        &mut next_local_def_id,
        &mut body_owner_map,
    );

    // Zonk the ADT definitions' field types through the inference table
    // *before* freezing. A synthetic enum variant (the async desugar's
    // state-machine `FooState::S_k { v_k }`) declares its result slot as
    // `TypeRef::Infer`; the struct-literal unification performed during
    // body checking (`S1 { v0: __v, .. }`) binds that var in the table but
    // never updates the `AdtDef` itself. Folding it here means the frozen
    // `TyCtx` — and thus codegen's layout pass — never sees a raw
    // `Infer(Ty(_))` in a field type. (Same pattern as the THIR zonk below,
    // just at a different point in the pipeline: THIR zonk runs after
    // obligation fulfillment because it may need obligation-bound vars;
    // ADT field vars are bound during body checking itself.)
    zonk::zonk_adt_defs(&infer, &mut ctx);

    // Zonk registered closure signatures. `check_expr`'s closure arm
    // records the closure's `FnSig` while the body's result type may
    // still be an inference variable (`|| 7` → `Infer(Int(IntVar(_)))`);
    // `zonk_bodies` folds the THIR body's `return_ty` but not this
    // separate registry, so codegen's `fn_abi_of` would otherwise panic
    // with `UnknownType(Infer)`.
    zonk::zonk_closure_sigs(&infer, &mut ctx);

    // Zonk registered function signatures. `try_builtin_method` re-registers
    // a builtin method's instantiated `FnSig` with fresh inference vars for
    // unresolved params; those are resolved during body checking but the
    // signature copy in `fn_sigs` keeps the raw `Infer`, so codegen would
    // panic with `UnknownType(Infer)`.
    zonk::zonk_fn_sigs(&infer, &mut ctx);

    // 3. Obligation fulfillment
    let frozen_ctx = ctx.freeze();

    let mut fulfill = FulfillmentCtx::new(&frozen_ctx, solver);
    fulfill.extend(all_obligations);

    if let Err(overflow) = fulfill.process_obligations(100_000) {
        // Point at the obligation that blew the limit; fall back to a dummy
        // span only if the obligation had no location either.
        diagnostics.push(GlyimDiagnostic::type_error(
            overflow.span,
            format!(
                "overflow evaluating obligation after {} steps: {:?}",
                overflow.depth, overflow.predicate
            ),
        ));
    }

    diagnostics.extend(fulfill.into_diagnostics());

    // Type-annotation-needed check (rustc E0282). After obligation
    // fulfillment every still-unbound `Infer(Ty(_))` represents a generic
    // argument nothing in the program ever pinned: `Result::Ok(5).unwrap()`
    // leaves `E` unconstrained, and `zonk_bodies` would fold that var to
    // `Ty::ERROR`, which then reaches codegen inside the ADT substitution
    // (`Adt(1011, [i32, ERROR])`) and ICEs the LLVM layout pass with
    // `UnknownType(Ty(0))`.
    //
    // Collected by `zonk_bodies` itself (plan M5.2 `zonk -> Result`): the
    // fold and the unresolved-walk share one pass, and the `Err` map —
    // keyed per owner with the spans the diagnostic must point at — feeds
    // `unresolved_ty_var_spans` below. The pipeline consults this map after
    // mono discovery and emits the diagnostic only for owners that are
    // actually reachable from `main`; unused stdlib templates stay silent.
    //
    // The collection runs *before* the fold inside `zonk_bodies` because
    // once zonk has run the unbound var has been replaced by `Ty::ERROR`
    // and the distinction between "no annotation possible" and "explicit
    // error sentinel" is lost.
    let unresolved_ty_var_spans: rustc_hash::FxHashMap<LocalDefId, Vec<glyim_span::Span>> =
        match zonk::zonk_bodies(&infer, &frozen_ctx, &mut thir_bodies) {
            Ok(()) => rustc_hash::FxHashMap::default(),
            Err(map) => map.into_iter().collect(),
        };

    // §3.5.18: after zonk, every literal's type is concrete — flag
    // unsuffixed literals whose value does not fit their inferred type.
    // Without this, `let a = 4294967296;` type-checks as i32 and wraps
    // to 0 at codegen (a Rust error, a silent wrong value here).
    diagnostics.extend(zonk::check_literal_ranges(&frozen_ctx, &thir_bodies));
    // Debug-only invariant: no THIR body may carry an int/float inference
    // variable after zonking. A failure here means a new `Ty` slot was added
    // to THIR without extending `zonk::walk_*`. Caught at the *source* —
    // before any downstream phase can misinterpret the raw type.
    for (owner, b) in &thir_bodies {
        debug_assert!(
            !zonk::body_has_infer_ints_or_floats(&frozen_ctx, b),
            "typeck invariant violated: THIR body {owner:?} still carries an \
             int/float inference variable after zonk; extend \
             `glyim_typeck::zonk` to cover the new `Ty` slot",
        );
    }
    debug_assert!(
        !zonk::adt_defs_have_infer_ints_or_floats(&frozen_ctx),
        "typeck invariant violated: an ADT field still carries an int/float \
         inference variable after zonk; extend `glyim_typeck::zonk` to cover \
         the field",
    );

    // Resolve inference variables in the collected per-expression types so the
    // public `expr_ty` query returns concrete types, not `TyKind::Infer(..)`.
    let mut expr_types: rustc_hash::FxHashMap<LocalDefId, rustc_hash::FxHashMap<ExprId, Ty>> =
        rustc_hash::FxHashMap::default();
    for (body_id, raw) in &all_expr_types {
        let mut resolved: rustc_hash::FxHashMap<ExprId, Ty> = rustc_hash::FxHashMap::default();
        for (eid, ty) in raw {
            let ty = infer.fully_resolve(&frozen_ctx, *ty).unwrap_or(*ty);
            resolved.insert(*eid, ty);
        }
        expr_types.insert(*body_id, resolved);
    }

    // Typed THIR boundary (plan M5.2): only bodies whose zonk passed and
    // whose declared signature slots carry no inference variable and no
    // `Ty::ERROR` sentinel become `TypedBody` — the only body form that
    // leaves typeck, and the only one MIR lowering accepts. Bodies rejected
    // here are exactly the ones `unresolved_ty_var_spans` reports; the
    // pipeline diagnoses the reachable ones after mono discovery and never
    // monomorphizes an unverified body.
    let mut typed_bodies: Vec<(LocalDefId, TypedBody)> = Vec::with_capacity(thir_bodies.len());
    for (owner, body) in thir_bodies {
        if let Ok(typed) = TypedBody::try_from_body(body, &frozen_ctx) {
            typed_bodies.push((owner, typed));
        }
    }

    let result = TypeckResult {
        typed_bodies,
        diagnostics,
        const_values: all_const_values.clone(),
        expr_types,
        unresolved_ty_var_spans,
        // Tier 6.4 seam: hand downstream consumers the HIR-BodyId →
        // typeck-LocalDefId translation. The two id counters are
        // independent (HIR lowers items in source order; typeck
        // allocates its own ids, see `body_owner_map`), so any caller
        // that holds a HIR `BodyId` must translate through this map
        // before querying `expr_ty` — guessing that the counters align
        // resolves the wrong body (or none).
        body_owners: body_owner_map,
    };
    (frozen_ctx, result)
}

/// LANG-SYN-NESTED-FN: mangled-name prefix HIR lowering assigns to a `fn`
/// item nested inside a function body:
/// `__glyim_nested_<enclosing_body_idx>_<seq>_<orig_name>`. The def-map
/// never registers nested fns (it only walks module items), so typeck
/// allocates them fresh `LocalDefId`s above the def-map range (like impl
/// methods) and resolves calls through the per-body `FnCtxt::nested_fns`
/// map instead of the def-map value namespace.
const NESTED_FN_PREFIX: &str = "__glyim_nested_";

/// Parsed pieces of a nested-fn item's mangled name
/// `__glyim_nested_<enclosing_body_idx>_<block_lo>_<block_hi>_<seq>_<orig>`.
struct NestedFnInfo {
    enclosing_body_idx: usize,
    /// Byte range of the innermost enclosing `Block` (visibility scope).
    block: (usize, usize),
    orig_name: String,
}

/// Parse a nested-fn item's mangled name, or `None` if `item` is not a
/// nested fn.
fn nested_fn_info(ctx: &TyCtxMut, item: &glyim_hir::Item) -> Option<NestedFnInfo> {
    if !matches!(item.kind, ItemKind::Fn(_)) {
        return None;
    }
    // Resolve through the type context's interner (as the other
    // registration passes do via `ctx.name_str(item.name)`): hand-built
    // HIRs in tests carry names from the test interner while
    // `hir.interner` is empty, and resolving through the latter panics.
    let rest = ctx.name_str(item.name).strip_prefix(NESTED_FN_PREFIX)?;
    let mut parts = rest.splitn(5, '_');
    let enclosing_body_idx: usize = parts.next()?.parse().ok()?;
    let block_lo: usize = parts.next()?.parse().ok()?;
    let block_hi: usize = parts.next()?.parse().ok()?;
    let _seq = parts.next()?;
    let orig_name = parts.next()?.to_string();
    if orig_name.is_empty() {
        return None;
    }
    Some(NestedFnInfo {
        enclosing_body_idx,
        block: (block_lo, block_hi),
        orig_name,
    })
}

/// LANG-SYN-NESTED-FN: allocate a fresh `LocalDefId` for every nested-fn
/// item, record the HIR `BodyId` -> `LocalDefId` translation in
/// `body_owner_map`, and pre-register its `FnSig` under that id. Runs
/// before any body is checked so enclosing bodies (and the nested fn
/// itself, for recursion) resolve calls through `FnCtxt::nested_fns` to
/// the allocated id — the same id the nested body's THIR owner carries,
/// which is what monomorphization keys on. Must run before the generic
/// top-level pre-registration passes, which would otherwise register the
/// sig under the HIR `item.id` fallback and collide with a def-map id.
fn pre_allocate_nested_fn_ids(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    hir: &glyim_hir::CrateHir,
    next_local_def_id: &mut usize,
    body_owner_map: &mut rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId>,
) {
    for (_item_id, item) in hir.items.iter_enumerated() {
        let Some(_info) = nested_fn_info(ctx, item) else {
            continue;
        };
        let ItemKind::Fn(f) = &item.kind else {
            continue;
        };
        let local_def_id = {
            let id = *next_local_def_id;
            *next_local_def_id += 1;
            LocalDefId::from_usize(id)
        };
        if let Some(bid) = f.body {
            body_owner_map.insert(bid, local_def_id);
        }
        let sig = tyconv::resolve_fn_sig(
            ctx,
            infer,
            def_map,
            diagnostics,
            &f.params,
            &f.return_ty,
            &f.generic_params,
            item.span,
            None,
        );
        let inputs =
            ctx.intern_substitution(sig.param_tys.iter().map(|t| GenericArg::Ty(*t)).collect());
        ctx.register_fn_sig(
            FnDefId::from_usize(local_def_id.index()),
            FnSig {
                inputs,
                output: sig.return_ty,
                c_variadic: false,
                unsafety: Safety::Safe,
                abi: abi_from_name(f.abi, ctx),
            },
        );
        ctx.register_fn_unsafe(FnDefId::from_usize(local_def_id.index()), f.is_unsafe);
    }
}

/// LANG-SYN-NESTED-FN: the nested fns potentially visible inside
/// `body_id`'s body: `(block byte range, written name, id)` for fns
/// nested directly in this body, plus — when this body is a nested fn's
/// own body — its siblings and itself (recursion). The block range scopes
/// each entry: a use site sees only entries whose block contains it
/// (innermost wins), so a fn declared in an inner block is invisible
/// after it ends and in sibling blocks. Names are interned in the type
/// context (the same interner the other registration passes use).
fn nested_fns_for_body(
    ctx: &TyCtxMut,
    hir: &glyim_hir::CrateHir,
    body_id: glyim_hir::BodyId,
    body_owner_map: &rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId>,
) -> Vec<((usize, usize), Name, FnDefId)> {
    let mut enclosing_idxs: Vec<usize> = vec![body_id.index()];
    for (_item_id, item) in hir.items.iter_enumerated() {
        let Some(info) = nested_fn_info(ctx, item) else {
            continue;
        };
        if let ItemKind::Fn(f) = &item.kind
            && f.body == Some(body_id)
        {
            enclosing_idxs.push(info.enclosing_body_idx);
        }
    }
    // Entries carry the innermost enclosing block's span; visibility is
    // decided per use site by span containment (see `FnCtxt::nested_fns`),
    // so a single flat list serves outer and nested bodies alike.
    let mut entries = Vec::new();
    for (_item_id, item) in hir.items.iter_enumerated() {
        let Some(info) = nested_fn_info(ctx, item) else {
            continue;
        };
        if !enclosing_idxs.contains(&info.enclosing_body_idx) {
            continue;
        }
        let ItemKind::Fn(f) = &item.kind else {
            continue;
        };
        let Some(bid) = f.body else { continue };
        let Some(&local) = body_owner_map.get(&bid) else {
            continue;
        };
        entries.push((
            info.block,
            ctx.resolver().intern(&info.orig_name),
            FnDefId::from_usize(local.index()),
        ));
    }
    entries
}

/// Pre-register every function's `FnSig` in every module (root and nested
/// `mod` children) so cross-module and forward references resolve. Mirrors
/// the `ItemKind::Fn` arm of `check_fn_items_in_module` (same `LocalDefId`
/// lookup) but runs before any body check. Registration is idempotent.
fn pre_register_fn_sigs_in_module(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    hir: &glyim_hir::CrateHir,
    item_ids: &[ItemId],
    module_id: ModuleId,
) {
    for item_id in item_ids {
        let item = match hir.items.get(*item_id) {
            Some(i) => i,
            None => continue,
        };
        match &item.kind {
            ItemKind::Fn(f) => {
                if nested_fn_info(ctx, item).is_some() {
                    continue; // nested fns: sig registered by pre_allocate_nested_fn_ids
                }
                let local_def_id = match def_map.modules[module_id].scope.values.get(&item.name) {
                    Some((id, _, _)) => *id,
                    None => LocalDefId::from_usize(item.id.index()),
                };
                let fn_id = FnDefId::from_usize(local_def_id.index());

                // Script 670: extern_fns registered BEFORE the sig-guard.
                if f.abi == Some(ctx.resolver().intern("C"))
                    || f.abi == Some(ctx.resolver().intern("c"))
                {
                    let name_str = ctx.name_str(item.name).to_string();
                    ctx.extern_fns.insert(fn_id, name_str);
                }

                // CONST-FN-REGISTRY: free fns whose value the compiler can
                // compute from the call's generic argument (`mem::size_of::<T>`).
                // Lowering folds a call to one of these into an integer
                // constant; without the name it cannot identify the callee
                // (the id alone is opaque).
                {
                    let name_str = ctx.name_str(item.name).to_string();
                    if matches!(name_str.as_str(), "size_of" | "align_of" | "needs_drop") {
                        ctx.const_fns.insert(fn_id, name_str);
                    }
                }

                // §3.5.30 piece 2b: track `unsafe fn` declaration on the
                // FnDefId. Registered *above* the sig-guard so it always
                // fires — another pass may have pre-registered the sig,
                // but we still need is_unsafe recorded. MVP scope: only
                // this free-fn site; impl and trait methods are documented
                // as a known limitation in KNOWN_GAPS.md.
                ctx.register_fn_unsafe(fn_id, f.is_unsafe);

                if ctx.fn_sig(fn_id).is_some() {
                    continue;
                }
                let sig = tyconv::resolve_fn_sig(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    &f.params,
                    &f.return_ty,
                    &f.generic_params,
                    item.span,
                    None,
                );
                let inputs = ctx.intern_substitution(
                    sig.param_tys.iter().map(|t| GenericArg::Ty(*t)).collect(),
                );
                ctx.register_fn_sig(
                    fn_id,
                    FnSig {
                        inputs,
                        output: sig.return_ty,
                        c_variadic: false,
                        unsafety: Safety::Safe,
                        abi: abi_from_name(f.abi, ctx),
                    },
                );
            }
            ItemKind::Mod(m) => {
                let child_mod = def_map.modules[module_id]
                    .children
                    .iter()
                    .find(|(n, _)| *n == item.name)
                    .map(|(_, id)| *id);
                if let Some(child_mod) = child_mod {
                    pre_register_fn_sigs_in_module(
                        ctx,
                        infer,
                        def_map,
                        diagnostics,
                        hir,
                        &m.children,
                        child_mod,
                    );
                }
            }
            _ => {}
        }
    }
}

/// Pre-allocate `LocalDefId`s for every impl method with a direct body, and
/// pre-register their `FnSig`s. Runs *before* `check_fn_items_in_module` so
/// that `check_path`'s `Type::method` resolution can find a callee whose impl
/// block is declared later in source order than the body being checked.
///
/// io.g is the motivating case: `impl Error { fn last_os_error }` calls
/// `ErrorKind::from_raw_os_error(..)`, but `impl ErrorKind` is declared
/// *after* `impl Error`. Without this pre-pass the callee's id had not yet
/// been assigned when the caller's body was type-checked, so `check_path`
/// silently returned `Ty::ERROR` — failing the codegen contract encoded by
/// `v15_t25_drop_error_type`.
fn pre_allocate_impl_method_ids(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &CrateDefMap,
    hir: &glyim_hir::CrateHir,
    item_ids: &[ItemId],
    module_id: ModuleId,
    next_local_def_id: &mut usize,
    body_owner_map: &mut rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId>,
) {
    for item_id in item_ids {
        let item = match hir.items.get(*item_id) {
            Some(i) => i,
            None => continue,
        };
        match &item.kind {
            ItemKind::Impl(impl_item) => {
                let param_map = tyconv::build_param_tys(ctx, &impl_item.generic_params);
                let mut throwaway: Vec<GlyimDiagnostic> = Vec::new();
                let self_ty = tyconv::resolve_type_ref(
                    ctx,
                    infer,
                    def_map,
                    &mut throwaway,
                    &impl_item.self_ty,
                    &param_map,
                    item.span,
                );
                for method in &impl_item.methods {
                    let Some(bid) = method.body else { continue };
                    let local_def_id = {
                        let id = *next_local_def_id;
                        *next_local_def_id += 1;
                        LocalDefId::from_usize(id)
                    };
                    body_owner_map.insert(bid, local_def_id);
                    let fn_id = FnDefId::from_usize(local_def_id.index());
                    // Register the trait-method dispatch entry HERE (a
                    // pre-pass) rather than only during body checking:
                    // bodies are checked in item order, so a caller
                    // checked before the impl's own item could not
                    // resolve `Type::method` (`S::default()`) or trait
                    // calls provided by it.
                    if let Some(trait_path) = &impl_item.trait_ref
                        && let Some(trait_def_id) = tyconv::resolve_path_to_trait_def_id(
                            def_map, ctx, trait_path, item.span,
                        )
                    {
                        ctx.register_impl_method(trait_def_id, self_ty, method.name, fn_id);
                    }
                    let combined_generics: Vec<glyim_hir::GenericParam> = impl_item
                        .generic_params
                        .iter()
                        .chain(method.generic_params.iter())
                        .cloned()
                        .collect();
                    let sig = tyconv::resolve_fn_sig(
                        ctx,
                        infer,
                        def_map,
                        &mut throwaway,
                        &method.params,
                        &method.return_ty,
                        &combined_generics,
                        item.span,
                        Some(self_ty),
                    );
                    let inputs = ctx.intern_substitution(
                        sig.param_tys.iter().map(|t| GenericArg::Ty(*t)).collect(),
                    );
                    ctx.register_fn_sig(
                        fn_id,
                        FnSig {
                            inputs,
                            output: sig.return_ty,
                            c_variadic: false,
                            unsafety: Safety::Safe,
                            abi: Abi::Glyim,
                        },
                    );
                    // §3.5.30 impl-method follow-up: record is_unsafe here
                    // in the pre-pass so calls from a body checked before
                    // the method's owning impl is fully walked still warn.
                    ctx.register_fn_unsafe(fn_id, method.is_unsafe);
                    let pre_self_ty_name: Option<Name> = match &impl_item.self_ty {
                        glyim_hir::TypeRef::Path(p) if p.segments.len() == 1 => {
                            Some(p.segments[0].name)
                        }
                        _ => None,
                    };
                    if let Some(tn) = pre_self_ty_name {
                        ctx.inherent_methods_by_name
                            .insert((tn, method.name), fn_id);
                    }
                }
            }
            ItemKind::Mod(m) => {
                let child_mod = def_map.modules[module_id]
                    .children
                    .iter()
                    .find(|(n, _)| *n == item.name)
                    .map(|(_, id)| *id);
                if let Some(child_mod) = child_mod {
                    pre_allocate_impl_method_ids(
                        ctx,
                        infer,
                        def_map,
                        hir,
                        &m.children,
                        child_mod,
                        next_local_def_id,
                        body_owner_map,
                    );
                }
            }
            _ => {}
        }
    }
}

/// Recursively type-check function definitions, walking the HIR `ModItem`
/// tree in lockstep with the def-map module tree.
///
/// Each function is registered under the def-map's `LocalDefId` (looked up by
/// name within its enclosing module), so the `FnDefId` used here matches the
/// one `check_path` derives from the def map when resolving a value-namespace
/// path (`foo`, `mod::foo`). The flat body-check loop in `typeck_crate` skips
/// `ModItem` children and delegates them here.
/// Seed a const evaluator with every already-evaluated `const`/`static`
/// visible in `module_id`'s value namespace, so an initializer may refer to
/// an earlier constant by name (`const B: u32 = A | C;`).
fn attach_const_values<'a>(
    mut evaluator: glyim_const_eval::ConstEvaluator<'a>,
    all_const_values: &rustc_hash::FxHashMap<ConstDefId, glyim_const_eval::ConstValue>,
    def_map: &CrateDefMap,
    module_id: ModuleId,
) -> glyim_const_eval::ConstEvaluator<'a> {
    for (name, (id, _, _)) in def_map.modules[module_id].scope.values.iter() {
        if let Some(value) = all_const_values.get(&ConstDefId::from_usize(id.index())) {
            evaluator = evaluator.with_const_value(*name, value.clone());
        }
    }
    evaluator
}

fn check_fn_items_in_module(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    all_obligations: &mut Vec<Obligation>,
    hir: &glyim_hir::CrateHir,
    local_krate: CrateId,
    trait_ctx: &TraitContext,
    all_expr_types: &mut rustc_hash::FxHashMap<LocalDefId, rustc_hash::FxHashMap<ExprId, Ty>>,
    thir_bodies: &mut Vec<(LocalDefId, thir::Body)>,
    all_const_values: &mut rustc_hash::FxHashMap<ConstDefId, glyim_const_eval::ConstValue>,
    item_ids: &[ItemId],
    module_id: ModuleId,
    next_local_def_id: &mut usize,
    body_owner_map: &mut rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId>,
) {
    for item_id in item_ids {
        let item = match hir.items.get(*item_id) {
            Some(i) => i,
            None => continue,
        };
        let item_span = item.span;
        match &item.kind {
            ItemKind::Fn(f) => {
                // The def map is the source of truth for a function's
                // LocalDefId; resolve it by name within the current module.
                // Functions not present in the def-map scope (e.g. `main`,
                // which the def-map treats specially) fall back to the legacy
                // per-item counter so they still get checked.
                let local_def_id = if nested_fn_info(ctx, item).is_some() {
                    // LANG-SYN-NESTED-FN: nested fns have no def-map entry;
                    // use the id `pre_allocate_nested_fn_ids` allocated
                    // above the def-map range (also recorded in
                    // `body_owner_map`, which `nested_fns_for_body` reads
                    // to build call-site `FnRef`s). Fall back to the HIR
                    // item id only if allocation somehow missed this fn.
                    f.body
                        .and_then(|bid| body_owner_map.get(&bid).copied())
                        .unwrap_or_else(|| LocalDefId::from_usize(item.id.index()))
                } else {
                    match def_map.modules[module_id].scope.values.get(&item.name) {
                        Some((id, _, _)) => *id,
                        // Fall back to the HIR `item.id` when the def-map does not
                        // track this item (e.g. `main`). This must match the id
                        // `discover_mono_roots` assigns to entry points so the
                        // MIR body is found during monomorphization.
                        None => LocalDefId::from_usize(item.id.index()),
                    }
                };
                let owner = DefId::new(local_krate, local_def_id);

                let sig = tyconv::resolve_fn_sig(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    &f.params,
                    &f.return_ty,
                    &f.generic_params,
                    item_span,
                    None,
                );

                let inputs = ctx.intern_substitution(
                    sig.param_tys.iter().map(|t| GenericArg::Ty(*t)).collect(),
                );
                ctx.register_fn_sig(
                    FnDefId::from_usize(local_def_id.index()),
                    FnSig {
                        inputs,
                        output: sig.return_ty,
                        c_variadic: false,
                        unsafety: Safety::Safe,
                        abi: abi_from_name(f.abi, ctx),
                    },
                );

                process_where_clauses(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    all_obligations,
                    &f.generic_params,
                    &f.where_clauses,
                    item_span,
                );

                if let Some(body_id) = f.body {
                    let params: Vec<(Name, Ty, Span)> = f
                        .params
                        .iter()
                        .zip(sig.param_tys.iter())
                        .map(|(p, ty)| (p.name, *ty, p.span))
                        .collect();
                    // Tier 6.4 seam: plain top-level functions must
                    // register their HIR-BodyId → LocalDefId translation
                    // too — without it, downstream consumers holding a
                    // HIR BodyId (LSP `type_at_offset`) cannot query
                    // `expr_ty`, which silently resolved nothing for
                    // every non-impl body.
                    body_owner_map.insert(body_id, local_def_id);
                    check_body(
                        ctx,
                        infer,
                        diagnostics,
                        all_obligations,
                        hir,
                        body_id,
                        owner,
                        sig.return_ty,
                        &params,
                        thir_bodies,
                        local_def_id,
                        def_map,
                        trait_ctx,
                        body_owner_map,
                        all_expr_types,
                        module_id,
                        &f.generic_params,
                        None,
                        f.attrs.clone(),
                    );
                }
            }
            ItemKind::Enum(enum_item) => {
                // Register the enum as an ADT so variant field types are
                // available for data-carrying variant constructors and pattern
                // matching. Resolve the enum's `LocalDefId` from the current
                // module's type namespace (works for both top-level and
                // module-nested enums).
                let enum_local = def_map
                    .modules
                    .get(module_id)
                    .and_then(|m| m.scope.types.get(&item.name))
                    .map(|(id, _, _)| *id);
                if let Some(enum_local) = enum_local {
                    let adt_id = if let Some(builtin) =
                        glyim_type::builtin_adts::BuiltinAdt::from_name(
                            def_map.interner.resolve(item.name),
                        ) {
                        AdtId::from_usize(builtin.adt_id() as usize)
                    } else {
                        AdtId::from_usize(enum_local.index())
                    };
                    // The enum's own generic params (e.g. `T` in `Poll<T>`) must
                    // be in scope when resolving variant field types, so
                    // `Ready(T)` yields a `TyKind::Param` rather than an
                    // `unresolved type`. (Mirrors `register_adt_item`.)
                    let param_map = tyconv::build_param_tys(ctx, &enum_item.generic_params);
                    let mut variants = Vec::new();
                    for variant in &enum_item.variants {
                        let mut fields = IndexVec::new();
                        for field in &variant.fields {
                            let field_ty = tyconv::resolve_type_ref(
                                ctx,
                                infer,
                                def_map,
                                diagnostics,
                                &field.ty,
                                &param_map,
                                field.span,
                            );
                            fields.push(FieldDef {
                                name: field.name,
                                ty: field_ty,
                            });
                        }
                        variants.push(VariantDef {
                            name: variant.name,
                            style: match variant.kind {
                                glyim_core::primitives::StructKind::Record => {
                                    glyim_type::adt_def::VariantStyle::Struct
                                }
                                glyim_core::primitives::StructKind::Tuple => {
                                    glyim_type::adt_def::VariantStyle::Tuple
                                }
                                glyim_core::primitives::StructKind::Unit => {
                                    glyim_type::adt_def::VariantStyle::Unit
                                }
                            },
                            fields,
                        });
                    }
                    ctx.register_adt(
                        adt_id,
                        AdtDef {
                            kind: AdtKind::Enum,
                            fields: IndexVec::new(),
                            variants,
                            generic_params: enum_item
                                .generic_params
                                .iter()
                                .filter(|p| {
                                    matches!(p.kind, glyim_hir::GenericParamKind::Type { .. })
                                })
                                .map(|p| p.name)
                                .collect(),
                        },
                    );
                }
            }
            ItemKind::Struct(struct_item) => {
                // Register the struct as an ADT so its field types are
                // available for struct-literal typing, field access, and
                // pattern destructuring. Resolve the struct's `LocalDefId`
                // from the current module's type namespace.
                let struct_local = def_map
                    .modules
                    .get(module_id)
                    .and_then(|m| m.scope.types.get(&item.name))
                    .map(|(id, _, _)| *id);
                if let Some(struct_local) = struct_local {
                    let adt_id = if let Some(builtin) =
                        glyim_type::builtin_adts::BuiltinAdt::from_name(
                            def_map.interner.resolve(item.name),
                        ) {
                        AdtId::from_usize(builtin.adt_id() as usize)
                    } else {
                        AdtId::from_usize(struct_local.index())
                    };
                    // Generic params of the struct are in scope when resolving
                    // its field types (e.g. `struct S<T> { x: T }`). Build the
                    // param map so `T` resolves to a type parameter.
                    let param_map = tyconv::build_param_tys(ctx, &struct_item.generic_params);
                    let mut fields = IndexVec::new();
                    for field in &struct_item.fields {
                        let field_ty = tyconv::resolve_type_ref(
                            ctx,
                            infer,
                            def_map,
                            diagnostics,
                            &field.ty,
                            &param_map,
                            field.span,
                        );
                        fields.push(FieldDef {
                            name: field.name,
                            ty: field_ty,
                        });
                    }
                    ctx.register_adt(
                        adt_id,
                        AdtDef {
                            kind: AdtKind::Struct,
                            fields,
                            variants: Vec::new(),
                            generic_params: struct_item
                                .generic_params
                                .iter()
                                .filter(|p| {
                                    matches!(p.kind, glyim_hir::GenericParamKind::Type { .. })
                                })
                                .map(|p| p.name)
                                .collect(),
                        },
                    );
                }
            }
            ItemKind::Mod(m) => {
                let child_mod = def_map.modules[module_id]
                    .children
                    .iter()
                    .find(|(n, _)| *n == item.name)
                    .map(|(_, id)| *id);
                if let Some(child_mod) = child_mod {
                    check_fn_items_in_module(
                        ctx,
                        infer,
                        def_map,
                        diagnostics,
                        all_obligations,
                        hir,
                        local_krate,
                        trait_ctx,
                        all_expr_types,
                        thir_bodies,
                        all_const_values,
                        &m.children,
                        child_mod,
                        next_local_def_id,
                        body_owner_map,
                    );
                }
            }
            ItemKind::Impl(impl_item) => {
                let impl_span = item_span;
                let param_map = tyconv::build_param_tys(ctx, &impl_item.generic_params);
                // Script 72: register this impl's generic-param bounds
                // (`impl<I: Iterator>`) BEFORE resolving the self-type and
                // method signatures. Signatures like `fn next(&mut self) ->
                // I::Item` need `param_bounds_for(I)` to know which trait
                // declares `Item`; the flat pass registers these later, too
                // late for signature resolution. Uses the exact same pattern
                // as the `register_bounds` closure in `typeck_crate`.
                for gp in &impl_item.generic_params {
                    if let glyim_hir::GenericParamKind::Type { bounds, .. } = &gp.kind {
                        for bound in bounds {
                            if let glyim_hir::TypeRef::Path(p) = bound {
                                if let Some(name) = p.as_name() {
                                    if let Some(local) =
                                        tyconv::resolve_path_to_local_def_id(ctx, def_map, p)
                                    {
                                        let tid = TraitDefId::from_usize(local.index());
                                        ctx.param_bounds
                                            .entry(gp.name)
                                            .or_default()
                                            .push((name, tid));
                                    }
                                }
                            }
                        }
                    }
                }
                let self_ty_opt = Some(tyconv::resolve_type_ref(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    &impl_item.self_ty,
                    &param_map,
                    impl_span,
                ));
                // Record `impl Drop for X` so `TyCtx::needs_drop` — the
                // single authority both `glyim-lower` and `glyim-opt`
                // consult — knows `X` carries a destructor. Without this,
                // `mark_has_drop` was never called by anything and
                // `needs_drop` returned `false` for every user type, so
                // `elaborate_scope_drops` emitted no `Drop` terminators and
                // *no user `Drop` impl ever ran*. (It also meant the SEH
                // funclet path had no cleanup edges to emit, which is why
                // the Windows exception-handling support looked unreachable.)
                //
                // Done once per impl (not per method) because the answer is a
                // property of the *type*, and an impl block with zero methods
                // — `impl Drop for X {}` — still declares the destructor.
                if let (Some(trait_path), Some(self_ty)) = (&impl_item.trait_ref, self_ty_opt)
                    && let Some(trait_name) = trait_path.as_name()
                    && ctx.name_str(trait_name) == "Drop"
                    && let glyim_type::TyKind::Adt(adt_id, _) = ctx.ty_kind(self_ty)
                {
                    ctx.mark_has_drop(*adt_id);
                }
                for method in &impl_item.methods {
                    // Look up the id assigned by `pre_allocate_impl_method_ids`
                    // (which runs before any body check); fall back to a fresh
                    // allocation for methods without a direct body (trait
                    // defaults, where the pre-pass has no `BodyId` to key on).
                    let local_def_id = if let Some(id) = method
                        .body
                        .and_then(|bid| body_owner_map.get(&bid).copied())
                    {
                        id
                    } else {
                        let id = *next_local_def_id;
                        *next_local_def_id += 1;
                        LocalDefId::from_usize(id)
                    };
                    let owner = DefId::new(local_krate, local_def_id);
                    if let Some(bid) = method.body {
                        body_owner_map.insert(bid, local_def_id);
                    }
                    let combined_generics: Vec<glyim_hir::GenericParam> = impl_item
                        .generic_params
                        .iter()
                        .chain(method.generic_params.iter())
                        .cloned()
                        .collect();
                    let sig = tyconv::resolve_fn_sig(
                        ctx,
                        infer,
                        def_map,
                        diagnostics,
                        &method.params,
                        &method.return_ty,
                        &combined_generics,
                        impl_span,
                        self_ty_opt,
                    );
                    let inputs = ctx.intern_substitution(
                        sig.param_tys.iter().map(|t| GenericArg::Ty(*t)).collect(),
                    );
                    ctx.register_fn_sig(
                        FnDefId::from_usize(local_def_id.index()),
                        FnSig {
                            inputs,
                            output: sig.return_ty,
                            c_variadic: false,
                            unsafety: Safety::Safe,
                            abi: Abi::Glyim,
                        },
                    );
                    // §3.5.30 impl-method follow-up: propagate unsafe flag.
                    ctx.register_fn_unsafe(
                        FnDefId::from_usize(local_def_id.index()),
                        method.is_unsafe,
                    );
                    // Script 690 (re-applied): register the inherent-method
                    // mapping. Use the HIR `self_ty` path's *name* directly
                    // — the resolved Ty is unreliable (Error/ErrorKind may
                    // silently become Ty::ERROR if not yet registered in the
                    // module's type scope when impls are scanned).
                    let method_name = method.name;
                    let fn_def_id = FnDefId::from_usize(local_def_id.index());
                    let self_type_name: Option<Name> = match &impl_item.self_ty {
                        glyim_hir::TypeRef::Path(p) if p.segments.len() == 1 => {
                            Some(p.segments[0].name)
                        }
                        _ => None,
                    };
                    if let Some(tn) = self_type_name {
                        ctx.inherent_methods_by_name
                            .insert((tn, method_name), fn_def_id);
                    }
                    if let Some(self_ty) = self_ty_opt
                        && let glyim_type::TyKind::Adt(self_adt_id, _) = ctx.ty_kind(self_ty)
                    {
                        ctx.inherent_method_fns
                            .insert((*self_adt_id, method_name), fn_def_id);
                    }
                    if let (Some(trait_path), Some(self_ty)) = (&impl_item.trait_ref, self_ty_opt) {
                        if let Some(trait_def_id) = tyconv::resolve_path_to_trait_def_id(
                            def_map, ctx, trait_path, impl_span,
                        ) {
                            // Key on the exact `Self` type — this covers
                            // primitives (`impl FromStr for i32`), which have
                            // no `AdtId`, as well as user ADTs.
                            ctx.register_impl_method(
                                trait_def_id,
                                self_ty,
                                method.name,
                                FnDefId::from_usize(local_def_id.index()),
                            );
                        }
                    }
                    process_where_clauses(
                        ctx,
                        infer,
                        def_map,
                        diagnostics,
                        all_obligations,
                        &impl_item.generic_params,
                        &impl_item.where_clauses,
                        impl_span,
                    );
                    // The method's own where clauses (e.g.
                    // `fn fill(..) where T: Clone`): concrete self-type
                    // bounds still produce obligations; param bounds are
                    // recorded as assumptions by the `register_bounds`
                    // pass in `typeck_crate`.
                    if !method.where_clauses.is_empty() {
                        process_where_clauses(
                            ctx,
                            infer,
                            def_map,
                            diagnostics,
                            all_obligations,
                            &combined_generics,
                            &method.where_clauses,
                            impl_span,
                        );
                    }
                    let body_id = method.body.or_else(|| {
                        find_trait_default_body(hir, &impl_item.trait_ref, method.name)
                    });
                    if let Some(body_id) = body_id {
                        let params: Vec<(Name, Ty, Span)> = method
                            .params
                            .iter()
                            .zip(sig.param_tys.iter())
                            .map(|(p, ty)| (p.name, *ty, p.span))
                            .collect();
                        check_body(
                            ctx,
                            infer,
                            diagnostics,
                            all_obligations,
                            hir,
                            body_id,
                            owner,
                            sig.return_ty,
                            &params,
                            thir_bodies,
                            local_def_id,
                            def_map,
                            trait_ctx,
                            body_owner_map,
                            all_expr_types,
                            module_id,
                            &combined_generics,
                            self_ty_opt,
                            method.attrs.clone(),
                        );
                    } else {
                        diagnostics.push(GlyimDiagnostic::type_error(
                            impl_span,
                            format!(
                                "method `{}` has no implementation and no default",
                                ctx.name_str(method.name)
                            ),
                        ));
                    }
                }
                // TRAIT-DEFAULT-METHODS: for `impl Trait for P { }` with
                // no methods overridden, the loop above iterates nothing.
                // Check each *un-overridden* trait default body so the
                // call site can resolve to a real FnDefId. If the body
                // fails to check (e.g. it references `Self::Item` which
                // this impl doesn't pin), roll back the diagnostics,
                // inference state, and allocated LocalDefId — a clear
                // diagnostic beats a silent wrong value, and the stdlib's
                // generic trait defaults (Iterator, Read, …) don't break
                // the compile.
                let impl_method_names: rustc_hash::FxHashSet<Name> =
                    impl_item.methods.iter().map(|m| m.name).collect();
                if let Some(trait_path) = &impl_item.trait_ref
                    && let Some(trait_name) = trait_path.as_name()
                {
                    let trait_methods: Vec<_> = hir
                        .items
                        .iter()
                        .find_map(|t_item| {
                            let ItemKind::Trait(trait_item) = &t_item.kind else {
                                return None;
                            };
                            if t_item.name != trait_name {
                                return None;
                            }
                            Some(trait_item.methods.clone())
                        })
                        .unwrap_or_default();
                    let trait_def_id_opt =
                        tyconv::resolve_path_to_trait_def_id(def_map, ctx, trait_path, impl_span);
                    for tm in &trait_methods {
                        if impl_method_names.contains(&tm.name) {
                            continue;
                        }
                        let Some(body_id) = tm.default_body else {
                            continue;
                        };
                        let local_def_id = {
                            let id = *next_local_def_id;
                            *next_local_def_id += 1;
                            LocalDefId::from_usize(id)
                        };
                        let owner = DefId::new(local_krate, local_def_id);
                        let combined_generics: Vec<glyim_hir::GenericParam> = impl_item
                            .generic_params
                            .iter()
                            .chain(tm.generic_params.iter())
                            .cloned()
                            .collect();
                        let saved_diag_len = diagnostics.len();
                        let saved_infer = infer.snapshot();
                        let saved_thir_len = thir_bodies.len();
                        let saved_obligations_len = all_obligations.len();
                        body_owner_map.insert(body_id, local_def_id);
                        let sig = tyconv::resolve_fn_sig(
                            ctx,
                            infer,
                            def_map,
                            diagnostics,
                            &tm.params,
                            &tm.return_ty,
                            &combined_generics,
                            impl_span,
                            self_ty_opt,
                        );
                        let inputs = ctx.intern_substitution(
                            sig.param_tys.iter().map(|t| GenericArg::Ty(*t)).collect(),
                        );
                        ctx.register_fn_sig(
                            FnDefId::from_usize(local_def_id.index()),
                            FnSig {
                                inputs,
                                output: sig.return_ty,
                                c_variadic: false,
                                unsafety: Safety::Safe,
                                abi: Abi::Glyim,
                            },
                        );
                        // §3.5.30 impl-method follow-up: propagate unsafe
                        // flag for trait default methods reached via impls.
                        ctx.register_fn_unsafe(
                            FnDefId::from_usize(local_def_id.index()),
                            tm.is_unsafe,
                        );
                        if let (Some(self_ty), Some(trait_def_id)) = (self_ty_opt, trait_def_id_opt)
                        {
                            ctx.register_impl_method(
                                trait_def_id,
                                self_ty,
                                tm.name,
                                FnDefId::from_usize(local_def_id.index()),
                            );
                        }
                        let params: Vec<(Name, Ty, Span)> = tm
                            .params
                            .iter()
                            .zip(sig.param_tys.iter())
                            .map(|(p, ty)| (p.name, *ty, p.span))
                            .collect();
                        check_body(
                            ctx,
                            infer,
                            diagnostics,
                            all_obligations,
                            hir,
                            body_id,
                            owner,
                            sig.return_ty,
                            &params,
                            thir_bodies,
                            local_def_id,
                            def_map,
                            trait_ctx,
                            body_owner_map,
                            all_expr_types,
                            module_id,
                            &combined_generics,
                            self_ty_opt,
                            tm.attrs.clone(),
                        );
                        // Rollback on error: if this default body can't be
                        // checked for this impl (unresolvable projections,
                        // missing trait method resolution, etc.), unrecord
                        // it so the call site falls through to `Virtual` +
                        // a clean diagnostic instead of a garbage FnDefId.
                        let new_errors = diagnostics[saved_diag_len..]
                            .iter()
                            .any(|d| matches!(d.severity, glyim_diag::DiagSeverity::Error));
                        if new_errors {
                            diagnostics.truncate(saved_diag_len);
                            infer.rollback_to(saved_infer);
                            thir_bodies.truncate(saved_thir_len);
                            all_obligations.truncate(saved_obligations_len);
                            body_owner_map.remove(&body_id);
                        }
                    }
                }
            }
            ItemKind::Static(s) => {
                // Resolve the static's value type and register it so
                // `check_path` can produce a `StaticRef` with the right type.
                let static_def_id = if let Some((id, _, _)) =
                    def_map.modules[module_id].scope.values.get(&item.name)
                {
                    StaticDefId::from_usize(id.index())
                } else {
                    let id = *next_local_def_id;
                    *next_local_def_id += 1;
                    StaticDefId::from_usize(id)
                };
                let empty_params: FxHashMap<Name, Ty> = FxHashMap::default();
                let static_ty = tyconv::resolve_type_ref(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    &s.ty,
                    &empty_params,
                    item.span,
                );
                ctx.register_static_ty(static_def_id, static_ty);
                ctx.register_static_is_mut(static_def_id, s.is_mut);
                ctx.register_const_ty(ConstDefId::from_usize(static_def_id.index()), static_ty);

                // Const-evaluate the static's initializer so lowering can
                // fold the static to a `MirConst`. Statics and consts share
                // the same `LocalDefId` raw id space; the value is stored
                // under a `ConstDefId` aliasing the static's raw id.
                if let (Some(body_id), Some(root_expr)) = (s.body, s.root_expr) {
                    let const_alias = ConstDefId::from_usize(static_def_id.index());
                    let primitive_tys = glyim_const_eval::ConstEvaluator::build_primitive_tys(ctx);
                    let body = &hir.bodies[body_id];
                    let mut evaluator = glyim_const_eval::ConstEvaluator::new(body)
                        .with_interner(ctx.resolver())
                        .with_ty_ctx(ctx, primitive_tys);
                    for fn_item in hir.items.iter() {
                        if matches!(fn_item.kind, ItemKind::Fn(_)) {
                            let fn_local_def_id = def_map.modules[def_map.root]
                                .scope
                                .values
                                .get(&fn_item.name)
                                .map(|(id, _, _)| *id);
                            if let Some(local) = fn_local_def_id {
                                evaluator = evaluator
                                    .with_fn_def(fn_item.name, FnDefId::from_usize(local.index()));
                            }
                        }
                    }
                    evaluator =
                        attach_const_values(evaluator, all_const_values, def_map, module_id);
                    // A `static`'s initializer must be const-evaluable
                    // (Rust E0015: "cannot call non-const fn in statics").
                    // Previously the error was swallowed here and
                    // `lower_rvalue`'s `StaticRef` arm silently fell back to
                    // `MirConstKind::Error`, which codegen turned into a
                    // runtime `0` — a silent miscompile. Surface the eval
                    // failure as a diagnostic, mirroring the `const` arm
                    // (which already propagates `into_diagnostic` for
                    // primitive-typed constants).
                    match evaluator.evaluate(root_expr) {
                        Ok(value) => {
                            all_const_values.insert(const_alias, value);
                        }
                        Err(e) => {
                            diagnostics.push(e.into_diagnostic());
                        }
                    }
                }
            }
            ItemKind::Const(c) => {
                // Resolve the constant's value type and register it so
                // `check_path` can produce a `ConstRef` with the right type.
                //
                // Script 53: if the const's declared type is a *user-defined*
                // type in the same module as the const (e.g.
                // `mod m { pub struct S; pub const GLOBAL: S = S; }`), a
                // bare `resolve_type_ref` on `c.ty` resolves `S` in the crate
                // root scope (it has no notion of the current module), so
                // `S` is unresolved and the const's type silently becomes
                // `Ty::ERROR`. Later, `check_path` sees `m::GLOBAL` resolve
                // to a ConstDefId whose type is `Error`, and reports
                // "cannot apply ... to non-pointer type" or similar.
                //
                // Fix: pre-register any ADT names referenced by the const's
                // type that live in `module_id` (or its ancestors) into
                // `adt_by_name`, so `resolve_name_to_adt_ty`'s fallback path
                // (which uses `ctx.adt_id_by_name`) finds them. This is a
                // narrow, additive fix: it does not change how existing
                // consts (whose types are primitives or already-registered
                // structs) resolve.
                if let glyim_hir::TypeRef::Path(path) = &c.ty {
                    if let Some(first) = path.segments.first() {
                        // Only care about single-segment bare names.
                        if path.segments.len() == 1 {
                            // Try to resolve `first.name` through the
                            // const's defining module and every ancestor.
                            let mut cur = Some(module_id);
                            while let Some(mid) = cur {
                                if let Some((def_id, _vis, _span)) =
                                    def_map.modules[mid].scope.types.get(&first.name)
                                {
                                    // The lookup must use a *ctx*-interned
                                    // `Name` (`adt_by_name` is keyed by ctx's
                                    // interner, not the HIR/def-map interner).
                                    let name_str = def_map.interner.resolve(first.name).to_string();
                                    let ctx_name = ctx.resolver().intern(&name_str);
                                    if ctx.adt_id_by_name(ctx_name).is_none() {
                                        let adt_id = if let Some(builtin) =
                                            glyim_type::builtin_adts::BuiltinAdt::from_name(
                                                &name_str,
                                            ) {
                                            AdtId::from_usize(builtin.adt_id() as usize)
                                        } else {
                                            AdtId::from_usize(def_id.index())
                                        };
                                        ctx.register_adt_with_name(
                                            ctx_name,
                                            adt_id,
                                            glyim_type::adt_def::AdtDef {
                                                kind: glyim_type::adt_def::AdtKind::Struct,
                                                fields: glyim_core::arena::IndexVec::new(),
                                                variants: Vec::new(),
                                                generic_params: Vec::new(),
                                            },
                                        );
                                    }
                                    break;
                                }
                                cur = def_map.modules[mid].parent;
                            }
                        }
                    }
                }
                let const_def_id = if let Some((id, _, _)) =
                    def_map.modules[module_id].scope.values.get(&item.name)
                {
                    ConstDefId::from_usize(id.index())
                } else {
                    let id = *next_local_def_id;
                    *next_local_def_id += 1;
                    ConstDefId::from_usize(id)
                };
                let empty_params: FxHashMap<Name, Ty> = FxHashMap::default();
                let const_ty = tyconv::resolve_type_ref(
                    ctx,
                    infer,
                    def_map,
                    diagnostics,
                    &c.ty,
                    &empty_params,
                    item_span,
                );
                ctx.register_const_ty(const_def_id, const_ty);

                // Part C: const value materialization. Evaluate the constant's
                // initializer body (lowered in HIR) to a `ConstValue` and store
                // it so MIR lowering can fold `ConstRef` into a concrete
                // `MirConstKind`. Evaluation failures are surfaced as
                // diagnostics rather than silently producing a wrong value.
                //
                // Script 55: skip evaluation entirely for constants whose
                // declared type is a non-primitive ADT (a unit struct, an
                // opaque value, a user type). The const-evaluator's `Expr::Path`
                // handler cannot fold a bare type-name path like
                // `const GLOBAL: Global = Global;` — `GLOBAL` refers to a
                // user type outside the evaluator's environment — so it emits
                // `[C0001] path expressions not yet supported in const eval
                // for non-local paths`, aborting compilation. For these
                // constants, the *type* is what downstream code needs
                // (`GLOBAL.alloc(...)` just resolves the method on `Global`);
                // the value is a compile-time placeholder that MIR lowering
                // will materialize from the ADT's default field layout.
                // Script 57: try to evaluate the constant's initializer
                // body. If evaluation fails AND the const's declared type is
                // a non-primitive ADT (a struct/enum whose value the
                // evaluator cannot fold — e.g. `const GLOBAL: Global =
                // Global;`, where the RHS is a bare type-name path the
                // evaluator doesn't model), skip silently: the type
                // registration above is what downstream code needs; the
                // value is a compile-time placeholder that MIR lowering
                // materialises from the ADT's default layout.
                //
                // For primitive-typed constants, evaluation errors are still
                // surfaced as diagnostics (a wrong `const X: i32` value is a
                // real bug).
                if let (Some(body_id), Some(root_expr)) = (c.body, c.root_expr) {
                    let primitive_tys = glyim_const_eval::ConstEvaluator::build_primitive_tys(ctx);
                    let body = &hir.bodies[body_id];
                    let mut evaluator = glyim_const_eval::ConstEvaluator::new(body)
                        .with_interner(ctx.resolver())
                        .with_ty_ctx(ctx, primitive_tys);
                    for fn_item in hir.items.iter() {
                        if matches!(fn_item.kind, ItemKind::Fn(_)) {
                            let fn_local_def_id = def_map.modules[def_map.root]
                                .scope
                                .values
                                .get(&fn_item.name)
                                .map(|(id, _, _)| *id);
                            if let Some(local) = fn_local_def_id {
                                evaluator = evaluator
                                    .with_fn_def(fn_item.name, FnDefId::from_usize(local.index()));
                            }
                        }
                    }
                    evaluator =
                        attach_const_values(evaluator, all_const_values, def_map, module_id);
                    match evaluator.evaluate(root_expr) {
                        Ok(value) => {
                            all_const_values.insert(const_def_id, value);
                        }
                        Err(e) => {
                            // Surface every evaluation failure. This used to be
                            // gated on `is_primitive` (the declared type), with
                            // ADT-typed consts silently skipped on the theory
                            // that MIR lowering would "materialize from the
                            // ADT's default field layout". Lowering has no such
                            // path — a non-folded const reached codegen as
                            // `MirConstKind::ConstRef` and ICEd with
                            // `[X0000] ConstRef(..) reached LLVM codegen`.
                            //
                            // The gate only existed because the const evaluator
                            // could not fold the stdlib's
                            // `const GLOBAL: Global = Global;` (a bare
                            // zero-field struct name used as a value). The
                            // evaluator now handles that via
                            // `ConstValue::StructCtor`, so the stdlib produces
                            // no eval errors and every remaining failure is a
                            // genuine bug in the source being compiled.
                            diagnostics.push(e.into_diagnostic());
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn check_body(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    _pending_obligations: &mut Vec<Obligation>,
    hir: &glyim_hir::CrateHir,
    body_id: glyim_hir::BodyId,
    owner: DefId,
    return_ty: Ty,
    params: &[(Name, Ty, Span)],
    thir_bodies: &mut Vec<(LocalDefId, thir::Body)>,
    local_def_id: LocalDefId,
    def_map: &glyim_def_map::CrateDefMap,
    _trait_ctx: &TraitContext,
    body_owner_map: &rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId>,
    expr_types: &mut rustc_hash::FxHashMap<LocalDefId, rustc_hash::FxHashMap<ExprId, Ty>>,
    module_id: glyim_def_map::ModuleId,
    // Generic parameters in scope for this body (fn-level, plus impl-level for
    // methods). Threaded through so `check_expr` can resolve `TypeRef`s written
    // inside the body (cast target, struct-literal path, …) against the same
    // param map `resolve_fn_sig` used for the signature.
    generic_params: &[glyim_hir::GenericParam],
    // Script 266: the enclosing impl's `Self` type, if this body belongs to an
    // impl method. Seeded into the body param map so `Self::method(...)` and
    // `Self { .. }` resolve to the impl's self ADT instead of falling through
    // to "unresolved value path" — 3 stdlib Default impls
    // (Vec/String/RawVec) hit exactly this.
    self_ty: Option<Ty>,
    body_attrs: Vec<glyim_hir::Attribute>,
) {
    let body = &hir.bodies[body_id];
    let env = env::LocalEnv::new();

    // Resolve the module that lexically contains this function (the declaring
    // module if registered, otherwise the explicitly-passed module, otherwise
    // the crate root). Path resolution starts here and walks up to the root.
    let current_module = module_id;

    // Build the body's generic param map *before* the `FnCtxt` literal: the
    // literal borrows `ctx` immutably (as a struct field), so the `&mut ctx`
    // that `build_param_tys` needs must complete first.
    let mut body_param_map = tyconv::build_param_tys(ctx, generic_params);
    if let Some(st) = self_ty {
        let self_name = ctx.resolver().intern("Self");
        body_param_map.insert(self_name, st);
    }
    // LANG-SYN-NESTED-FN: resolve this body's visible nested fns before
    // the literal moves `ctx` (same reason as `body_param_map` above).
    let nested_fns = nested_fns_for_body(ctx, hir, body_id, body_owner_map);
    let fn_ctxt = check_body::FnCtxt {
        ctx,
        infer,
        diagnostics,
        hir,
        body,
        env,
        return_ty,
        owner,
        expr_cache: rustc_hash::FxHashMap::default(),
        def_map,
        current_module,
        capture_log: Vec::new(),
        body_owner_map,
        param_map: body_param_map,
        pending_closure_expectation: None,
        expected_ty: None,
        in_callee_position: false,
        unsafe_depth: 0,
        body_attrs,
        nested_fns,
    };

    let (thir_body, body_expr_types) = fn_ctxt.check(params);
    thir_bodies.push((local_def_id, thir_body));
    // Hoist the per-expression type cache out of the (now-dropped) FnCtxt so
    // typeck_crate can resolve inference variables once obligation
    // fulfillment is complete.
    expr_types.insert(local_def_id, body_expr_types);
}

/// Collect the lifetime-parameter names introduced by an item's generics.
fn hrtb_lifetime_scope(params: &[glyim_hir::GenericParam]) -> Vec<Name> {
    params
        .iter()
        .filter_map(|gp| {
            if matches!(gp.kind, glyim_hir::GenericParamKind::Lifetime) {
                Some(gp.name)
            } else {
                None
            }
        })
        .collect()
}

/// Walk a HIR type and report every explicit reference lifetime that is not
/// bound by an enclosing `for<...>` binder or one of `scope`'s lifetimes.
fn check_type_ref_lifetimes(
    ctx: &TyCtxMut,
    ty: &glyim_hir::TypeRef,
    scope: &mut Vec<Name>,
    span: Span,
    diagnostics: &mut Vec<GlyimDiagnostic>,
) {
    use glyim_hir::TypeRef;
    match ty {
        TypeRef::Ref {
            inner, lifetime, ..
        } => {
            if let Some(lt) = lifetime
                && ctx.name_str(*lt) != "'static"
                && !scope.contains(lt)
            {
                diagnostics.push(GlyimDiagnostic::type_error(
                    span,
                    format!(
                        "lifetime `{}` is not bound by any enclosing `for<...>` binder",
                        ctx.name_str(*lt)
                    ),
                ));
            }
            check_type_ref_lifetimes(ctx, inner, scope, span, diagnostics);
        }
        TypeRef::For { lifetimes, inner } => {
            let saved = scope.len();
            scope.extend(lifetimes.iter().copied());
            check_type_ref_lifetimes(ctx, inner, scope, span, diagnostics);
            scope.truncate(saved);
        }
        TypeRef::Fn { params, ret } => {
            for p in params {
                check_type_ref_lifetimes(ctx, p, scope, span, diagnostics);
            }
            if let Some(r) = ret {
                check_type_ref_lifetimes(ctx, r, scope, span, diagnostics);
            }
        }
        TypeRef::RawPtr { inner, .. }
        | TypeRef::Slice(inner)
        | TypeRef::Array { inner, .. }
        | TypeRef::Dyn(inner) => check_type_ref_lifetimes(ctx, inner, scope, span, diagnostics),
        TypeRef::Tuple(elems) => {
            for e in elems {
                check_type_ref_lifetimes(ctx, e, scope, span, diagnostics);
            }
        }
        TypeRef::Path(path) => {
            for seg in &path.segments {
                if let Some(args) = &seg.generic_args {
                    for arg in args {
                        check_type_ref_lifetimes(ctx, arg, scope, span, diagnostics);
                    }
                }
            }
        }
        TypeRef::Never | TypeRef::Infer | TypeRef::Error => {}
    }
}

fn check_hrtb_generic_params(
    ctx: &TyCtxMut,
    params: &[glyim_hir::GenericParam],
    scope: &[Name],
    diagnostics: &mut Vec<GlyimDiagnostic>,
) {
    for gp in params {
        if let glyim_hir::GenericParamKind::Type { bounds, .. } = &gp.kind {
            for bound in bounds {
                let mut s = scope.to_vec();
                check_type_ref_lifetimes(ctx, bound, &mut s, gp.span, diagnostics);
            }
        }
    }
}

fn check_hrtb_where_clauses(
    ctx: &TyCtxMut,
    where_clauses: &[glyim_hir::where_clause::WhereClause],
    scope: &[Name],
    diagnostics: &mut Vec<GlyimDiagnostic>,
) {
    for wc in where_clauses {
        let mut s = scope.to_vec();
        check_type_ref_lifetimes(ctx, &wc.ty, &mut s, wc.span, diagnostics);
        for bound in &wc.bounds {
            let mut bs = s.clone();
            bs.extend(bound.lifetimes().iter().copied());
            if let Some(shape) = &bound.fn_shape {
                check_type_ref_lifetimes(ctx, shape, &mut bs, bound.span, diagnostics);
            }
            for seg in &bound.trait_path.segments {
                if let Some(args) = &seg.generic_args {
                    for arg in args {
                        check_type_ref_lifetimes(ctx, arg, &mut bs, bound.span, diagnostics);
                    }
                }
            }
        }
    }
}

fn check_hrtb_fn_sigs(
    ctx: &TyCtxMut,
    params: &[glyim_hir::Param],
    return_ty: &Option<glyim_hir::TypeRef>,
    scope: &[Name],
    span: Span,
    diagnostics: &mut Vec<GlyimDiagnostic>,
) {
    let mut s = scope.to_vec();
    for p in params {
        if let Some(ty) = &p.ty {
            check_type_ref_lifetimes(ctx, ty, &mut s, p.span, diagnostics);
        }
    }
    if let Some(ret) = return_ty {
        check_type_ref_lifetimes(ctx, ret, &mut s, span, diagnostics);
    }
}

/// Validate `for<'a>` binders across every item's signatures and bounds.
fn check_hrtb_lifetimes(
    ctx: &TyCtxMut,
    hir: &glyim_hir::CrateHir,
    diagnostics: &mut Vec<GlyimDiagnostic>,
) {
    for (_id, item) in hir.items.iter_enumerated() {
        match &item.kind {
            ItemKind::Fn(f) => {
                let scope = hrtb_lifetime_scope(&f.generic_params);
                check_hrtb_generic_params(ctx, &f.generic_params, &scope, diagnostics);
                check_hrtb_where_clauses(ctx, &f.where_clauses, &scope, diagnostics);
                check_hrtb_fn_sigs(ctx, &f.params, &f.return_ty, &scope, item.span, diagnostics);
            }
            ItemKind::Trait(t) => {
                let scope = hrtb_lifetime_scope(&t.generic_params);
                check_hrtb_generic_params(ctx, &t.generic_params, &scope, diagnostics);
                check_hrtb_where_clauses(ctx, &t.where_clauses, &scope, diagnostics);
                for m in &t.methods {
                    let mut ms = scope.clone();
                    ms.extend(hrtb_lifetime_scope(&m.generic_params));
                    check_hrtb_generic_params(ctx, &m.generic_params, &ms, diagnostics);
                    check_hrtb_fn_sigs(ctx, &m.params, &m.return_ty, &ms, item.span, diagnostics);
                }
            }
            ItemKind::Impl(im) => {
                let scope = hrtb_lifetime_scope(&im.generic_params);
                check_hrtb_generic_params(ctx, &im.generic_params, &scope, diagnostics);
                check_hrtb_where_clauses(ctx, &im.where_clauses, &scope, diagnostics);
                for m in &im.methods {
                    let mut ms = scope.clone();
                    ms.extend(hrtb_lifetime_scope(&m.generic_params));
                    check_hrtb_generic_params(ctx, &m.generic_params, &ms, diagnostics);
                    check_hrtb_where_clauses(ctx, &m.where_clauses, &ms, diagnostics);
                    check_hrtb_fn_sigs(ctx, &m.params, &m.return_ty, &ms, item.span, diagnostics);
                }
            }
            ItemKind::TypeAlias(ta) => {
                let scope = hrtb_lifetime_scope(&ta.generic_params);
                check_hrtb_generic_params(ctx, &ta.generic_params, &scope, diagnostics);
                check_hrtb_where_clauses(ctx, &ta.where_clauses, &scope, diagnostics);
                if let Some(ty) = &ta.ty {
                    let mut s = scope;
                    check_type_ref_lifetimes(ctx, ty, &mut s, item.span, diagnostics);
                }
            }
            ItemKind::Struct(st) => {
                let scope = hrtb_lifetime_scope(&st.generic_params);
                check_hrtb_generic_params(ctx, &st.generic_params, &scope, diagnostics);
                check_hrtb_where_clauses(ctx, &st.where_clauses, &scope, diagnostics);
                for field in &st.fields {
                    let mut s = scope.clone();
                    check_type_ref_lifetimes(ctx, &field.ty, &mut s, field.span, diagnostics);
                }
            }
            ItemKind::Enum(en) => {
                let scope = hrtb_lifetime_scope(&en.generic_params);
                check_hrtb_generic_params(ctx, &en.generic_params, &scope, diagnostics);
                check_hrtb_where_clauses(ctx, &en.where_clauses, &scope, diagnostics);
                for v in &en.variants {
                    for field in &v.fields {
                        let mut s = scope.clone();
                        check_type_ref_lifetimes(ctx, &field.ty, &mut s, field.span, diagnostics);
                    }
                }
            }
            _ => {}
        }
    }
}

fn process_where_clauses(
    ctx: &mut TyCtxMut,
    infer: &mut InferenceTable,
    def_map: &glyim_def_map::CrateDefMap,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    obligations: &mut Vec<Obligation>,
    generic_params: &[glyim_hir::GenericParam],
    where_clauses: &[glyim_hir::where_clause::WhereClause],
    _item_span: Span,
) {
    let param_map = tyconv::build_param_tys(ctx, generic_params);

    for wc in where_clauses {
        let ty = tyconv::resolve_type_ref(
            ctx,
            infer,
            def_map,
            diagnostics,
            &wc.ty,
            &param_map,
            wc.span,
        );
        if ctx.is_unresolved(ty) {
            continue;
        }

        for bound in &wc.bounds {
            // A bound on a type parameter (`where T: Clone`, `where F:
            // FnOnce()`) is an *assumption* of the item being declared: it
            // is supplied by the caller and can only be discharged once the
            // parameter is instantiated with a concrete type. The solver
            // has no `impl Clone for Param(T)` to find, so pushing it as a
            // well-formedness obligation here fails unconditionally for
            // *user-written* free-fn/impl where clauses with
            // `[T0001] trait bound not satisfied … TraitPredicate { …
            // Substitution(index=N) }` (LANG-GENERIC-WHERE). This was
            // previously special-cased to the `Fn`/`Send`/`Sync` lang
            // traits only (the thread.g `thread_trampoline` cascade);
            // every other param bound (`Clone`, `Copy`, `Ord`, …) hit the
            // bug. Stdlib-internal where clauses escaped it only because
            // they sit on impl *methods*, whose where clauses are never
            // lowered into `process_where_clauses`. Skip the obligation
            // whenever the self type is abstract (a type param or a
            // projection of one, e.g. `where T::Item: Ord`); the bound is
            // still recorded in `ctx.param_bounds` (the separate
            // `register_bounds` pass) so generic-receiver method dispatch
            // and associated-type projection inside the body work, and a
            // concrete instantiation that violates the bound surfaces at
            // the use site (method resolution on the concrete type).
            // Bounds on *concrete* self types (`where i32: Clone`) still
            // produce an obligation and are proved here as before.
            if matches!(
                ctx.ty_kind(ty),
                glyim_type::TyKind::Param(_) | glyim_type::TyKind::Projection(_)
            ) {
                continue;
            }

            // A parenthesized `Fn`-family bound is checked structurally: the
            // bound's callable shape must match the concrete self type's
            // signature. This covers `where fn(&i32) -> &i32: for<'a>
            // Fn(&'a i32) -> &'a i32` (and its mismatches) without asking the
            // trait solver for an `impl Fn for fn(..)` it does not have.
            if let Some(fn_shape) = &bound.fn_shape {
                if let glyim_type::TyKind::FnPtr(got_sig) = ctx.ty_kind(ty).clone() {
                    let expected = tyconv::resolve_type_ref(
                        ctx,
                        infer,
                        def_map,
                        diagnostics,
                        fn_shape,
                        &param_map,
                        bound.span,
                    );
                    if let glyim_type::TyKind::FnPtr(exp_sig) = ctx.ty_kind(expected).clone()
                        && (got_sig.inputs != exp_sig.inputs || got_sig.output != exp_sig.output)
                    {
                        let quantifier = if bound.lifetimes().is_empty() {
                            "bound".to_string()
                        } else {
                            "higher-ranked bound".to_string()
                        };
                        diagnostics.push(GlyimDiagnostic::type_error(
                            bound.span,
                            format!("function signature does not satisfy the {quantifier}"),
                        ));
                    }
                }
                continue;
            }

            let trait_path = &bound.trait_path;
            let trait_def_id = if let Some(id) =
                tyconv::resolve_path_to_trait_def_id(def_map, ctx, trait_path, bound.span)
            {
                Some(id)
            } else {
                let path_str = trait_path
                    .segments
                    .iter()
                    .map(|s| ctx.name_str(s.name))
                    .collect::<Vec<_>>()
                    .join("::");
                diagnostics.push(GlyimDiagnostic::type_error(
                    bound.span,
                    format!("unresolved trait `{path_str}` in where clause"),
                ));
                None
            };

            if let Some(trait_def_id) = trait_def_id {
                let trait_ref = TraitRef {
                    def_id: trait_def_id,
                    substs: ctx.intern_substitution(vec![GenericArg::Ty(ty)]),
                };
                let trait_pred = TraitPredicate {
                    trait_ref,
                    polarity: ImplPolarity::Positive,
                };
                obligations.push(Obligation {
                    predicate: Predicate::Trait(trait_pred),
                    cause: ObligationCause {
                        span: bound.span,
                        code: glyim_solve::ObligationCauseCode::WellFormed,
                    },
                });
            }
        }
    }
}

/// Map an HIR `extern "C"` ABI name (if any) to a `glyim_core::Abi`.
/// `None` (no `extern` qualifier) is the default Glyim ABI. The recognized
/// strings are "C" and "system"; anything else falls back to Glyim
/// (unstub-5 Phase 4).
fn abi_from_name(abi: Option<Name>, ctx: &TyCtxMut) -> Abi {
    match abi {
        None => Abi::Glyim,
        Some(name) => match ctx.name_str(name) {
            "C" | "c" => Abi::C,
            "system" => Abi::System,
            _ => Abi::Glyim,
        },
    }
}

fn find_trait_default_body(
    hir: &glyim_hir::CrateHir,
    trait_ref_path: &Option<glyim_hir::Path>,
    method_name: Name,
) -> Option<glyim_hir::BodyId> {
    let trait_path = trait_ref_path.as_ref()?;
    let trait_name = trait_path.as_name()?;

    for (_item_id, item) in hir.items.iter_enumerated() {
        if let ItemKind::Trait(trait_item) = &item.kind {
            if item.name == trait_name {
                for method in &trait_item.methods {
                    if method.name == method_name {
                        return method.default_body;
                    }
                }
            }
        }
    }
    None
}
#[cfg(test)]
mod tests;

impl TypeckResult {
    /// Translate a HIR `BodyId` to the `LocalDefId` typeck allocated for
    /// its owner — the key space [`TypeckResult::expr_ty`] queries in.
    /// `None` when the body was never checked (e.g. it belongs to an item
    /// typeck skipped). Consumers holding a HIR `BodyId` must go through
    /// this map: the HIR and typeck id counters are independent, so a
    /// raw HIR owner id resolves the wrong body or none at all.
    #[must_use]
    pub fn body_owner(&self, body_id: glyim_hir::BodyId) -> Option<LocalDefId> {
        self.body_owners.get(&body_id).copied()
    }

    /// Resolved type of a HIR expression.
    ///
    /// Returns `None` if `body_id`/`expr_id` was not checked (e.g. the body
    /// had no `Fn` item, or the id is out of range). The type is fully
    /// resolved (no inference variables) — see `typeck_crate`'s post-
    /// fulfillment resolution step.
    #[must_use]
    pub fn expr_ty(&self, body_id: LocalDefId, expr_id: usize) -> Option<Ty> {
        self.expr_types
            .get(&body_id)
            .and_then(|m| m.get(&ExprId::from_usize(expr_id)))
            .copied()
    }
    /// Resolved type of a HIR pattern.
    ///
    /// Patterns are not yet collected into a per-`PatId` cache during
    /// `typeck_crate`, so this returns `None` rather than a fake value.
    /// Wiring pattern-type collection (mirroring `expr_types`) is a follow-up.
    #[must_use]
    pub fn pat_ty(&self, _body_id: LocalDefId, _pat_id: usize) -> Option<Ty> {
        None
    }
    /// adjustments.
    #[must_use]
    pub fn adjustments(&self, _body_id: LocalDefId, _expr_id: usize) -> &[Adjustment] {
        &[]
    }
}
