//! Monomorphization: instantiate generic MIR bodies with concrete types.

use glyim_core::arena::IndexVec;
use glyim_core::def_id::{ConstDefId, CrateId, DefId, FnDefId, LocalDefId, StaticDefId};

/// Script 589: compiler-synthesized fn ids have no HIR body — codegen
/// lowers them as intrinsics (builtins), ctor thunks, or closure bodies
/// emitted directly from their registrations — so mono collection must
/// not enqueue them as user-function mono items.
///
/// Synthetic ranges above the user def-map index space: builtin methods
/// at the top of the `FnDefId` space (`is_synthetic_builtin`), ctor fns
/// from `500_000` (`TyCtxMut::next_ctor_fn_id`), and closure fns whose ids
/// derive from synthetic closure ADT ids at `2_000_000`
/// (`TyCtxMut::synthetic_adt_counter`). The pre-fix guard was a single
/// `>= 9_000` that conflated all three (and collided with the 9000th
/// user definition); user programs with ≥500k top-level items remain
/// unsupported by mono collection, as before.
fn is_builtin_fn_id(def_id: FnDefId) -> bool {
    def_id.is_synthetic_builtin() || def_id.to_raw() >= 500_000
}
use glyim_layout::LayoutComputer;
use glyim_mir::{self, MirConstKind, Operand, Rvalue, StatementKind, TerminatorKind};
use glyim_type::*;
use std::sync::Arc;

glyim_core::define_idx!(MonoItemId);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
/// `MonoItem`.
pub enum MonoItem {
    /// `Variant`.
    Fn {
        /// `Struct`.
        def_id: FnDefId,
        /// `Struct`.
        substs: Substitution,
    },
    /// `Variant`.
    Const {
        /// `Struct`.
        def_id: ConstDefId,
        /// `Struct`.
        substs: Substitution,
    },
    /// `Variant`.
    Static {
        /// `Struct`.
        def_id: StaticDefId,
    },
    /// `Variant`.
    DropGlue {
        /// `Struct`.
        ty: Ty,
    },
}

#[derive(Clone, Debug)]
/// `MonoItemData`.
pub struct MonoItemData {
    /// `Struct`.
    pub item: MonoItem,
    /// `Struct`.
    pub body: Arc<glyim_mir::Body>,
    /// The linker symbol this item is emitted under: a
    /// `glyim_type::Symbol` minted by the single mangler (plan M5.3),
    /// derived from the *same* `(FnDefId, Substitution)` pair (or family
    /// identity) that produced the item.
    pub symbol: Symbol,
    /// `Struct`.
    pub source_module: u32,
}

/// `MonoCtx`.
pub struct MonoCtx<'a> {
    items: IndexVec<MonoItemId, MonoItemData>,
    queue: std::collections::VecDeque<MonoItem>,
    seen: rustc_hash::FxHashSet<MonoItem>,
    cache: rustc_hash::FxHashMap<MonoItem, MonoItemId>,
    drop_locals: Vec<glyim_mir::LocalIdx>,
    /// Optional type context, used to derive generic substitutions from call
    /// argument types during monomorphization (closes the single-await
    /// `TyKind::Error` codegen gap for generic `Future::Output`/`block_on`).
    ty_ctx: Option<&'a TyCtx>,
    /// T124-PATCHED [PIPE-4]: optional `LocalDefId → ModuleId` map. When
    /// provided (by the pipeline), each `MonoItemData::source_module` is
    /// set to the module id of the item's defining def. When absent
    /// (tests, ad-hoc callers), it defaults to 0 — matching the previous
    /// single-CGU behaviour.
    def_to_module: Option<&'a rustc_hash::FxHashMap<glyim_core::def_id::LocalDefId, u32>>,
    /// T101-PATCHED [LOW-10]: optional map of *pre-substitution* MIR
    /// bodies keyed by `DefId`. `polymorphize_and_deduplicate` needs the
    /// pre-subst body to see `TyKind::Param` and correctly identify used
    /// generic parameters. The substituted body (which is what
    /// `MonoItemData::body` holds, and what codegen consumes) has every
    /// `Param` already replaced, so analyzing it always reports all-false
    /// and the dedup then merges `f::<i32>` with `f::<String>` — a
    /// wrong-code bug the earlier T101 deferral note flagged. When this
    /// is None (unit tests), deduplication falls back to the previous
    /// (incorrect-but-narrower) behavior.
    pre_subst_bodies:
        Option<&'a std::collections::BTreeMap<glyim_core::def_id::DefId, Arc<glyim_mir::Body>>>,
}

impl<'a> MonoCtx<'a> {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        Self {
            items: IndexVec::new(),
            queue: std::collections::VecDeque::new(),
            seen: rustc_hash::FxHashSet::default(),
            def_to_module: None,
            pre_subst_bodies: None,
            cache: rustc_hash::FxHashMap::default(),
            drop_locals: Vec::new(),
            ty_ctx: None,
        }
    }

    /// Attach a type context so generic call sites can be instantiated from
    /// their concrete argument types (rather than the often-empty substitution
    /// carried by the callee constant).
    pub fn with_ty_ctx(&mut self, ty_ctx: &'a TyCtx) {
        self.ty_ctx = Some(ty_ctx);
    }

    fn enqueue(&mut self, item: MonoItem) {
        // Script 672b: extern fns have no MIR body.
        if let MonoItem::Fn { def_id, .. } = &item
            && let Some(ty_ctx) = self.ty_ctx
            && ty_ctx.extern_fn_name(*def_id).is_some()
        {
            return;
        }

        if !self.seen.contains(&item) && !self.cache.contains_key(&item) {
            self.queue.push_back(item);
        }
    }

    /// T124-PATCHED [PIPE-4]: supply a def-to-module map so each
    /// `MonoItemData::source_module` reflects the item's declaring module
    /// rather than a hardcoded 0.
    pub fn with_def_to_module(
        &mut self,
        map: &'a rustc_hash::FxHashMap<glyim_core::def_id::LocalDefId, u32>,
    ) {
        self.def_to_module = Some(map);
    }

    /// T101-PATCHED [LOW-10]: supply the pre-substitution body map so
    /// `polymorphize_and_deduplicate` can analyze `TyKind::Param` usage.
    pub fn with_pre_subst_bodies(
        &mut self,
        bodies: &'a std::collections::BTreeMap<glyim_core::def_id::DefId, Arc<glyim_mir::Body>>,
    ) {
        self.pre_subst_bodies = Some(bodies);
    }

    /// collect.
    pub fn collect(
        &mut self,
        start: &[MonoItem],
        mir_bodies: &dyn Fn(DefId, &Substitution) -> Arc<glyim_mir::Body>,
        drop_glue_body: &dyn Fn(Ty) -> Arc<glyim_mir::Body>,
    ) {
        for item in start {
            if self.cache.contains_key(item) || self.seen.contains(item) {
                continue;
            }
            // Script 672b: extern fns have no MIR body — never enqueue.
            if let MonoItem::Fn { def_id, .. } = item
                && let Some(ty_ctx) = self.ty_ctx
                && ty_ctx.extern_fn_name(*def_id).is_some()
            {
                continue;
            }
            self.queue.push_back(item.clone());
        }
        self.drain_queue(mir_bodies, drop_glue_body);
    }

    /// Scan `body` for the mono items it references and collect them (and
    /// their transitive references). Used for bodies codegen emits outside
    /// the mono root set (closure bodies): without this their callees are
    /// forward-declared but never defined.
    pub fn collect_from_body(
        &mut self,
        body: &glyim_mir::Body,
        mir_bodies: &dyn Fn(DefId, &Substitution) -> Arc<glyim_mir::Body>,
        drop_glue_body: &dyn Fn(Ty) -> Arc<glyim_mir::Body>,
    ) {
        self.scan_body_for_refs(body);
        self.drain_queue(mir_bodies, drop_glue_body);
    }

    /// Drain the pending queue: fetch/scan bodies until it empties.
    fn drain_queue(
        &mut self,
        mir_bodies: &dyn Fn(DefId, &Substitution) -> Arc<glyim_mir::Body>,
        drop_glue_body: &dyn Fn(Ty) -> Arc<glyim_mir::Body>,
    ) {
        while let Some(item) = self.queue.pop_front() {
            if self.seen.contains(&item) || self.cache.contains_key(&item) {
                continue;
            }
            self.seen.insert(item.clone());

            let body = match &item {
                MonoItem::Fn { def_id, substs } => mir_bodies(
                    DefId::new(
                        CrateId::from_usize(0),
                        LocalDefId::from_usize(def_id.index()),
                    ),
                    substs,
                ),
                MonoItem::Const { def_id, substs } => mir_bodies(
                    DefId::new(
                        CrateId::from_usize(0),
                        LocalDefId::from_usize(def_id.index()),
                    ),
                    substs,
                ),
                MonoItem::Static { def_id } => {
                    // T110-PATCHED [LOW-12]: fetch the static's real body
                    // from the pipeline's `mir_bodies` provider (populated
                    // by T177's `lower_static_def`). The DefId key is
                    // `(CrateId(0), LocalDefId)` where the LocalDefId is
                    // the one the HIR allocated for this static — the
                    // same key used for fn bodies. Falls back to the
                    // dummy body only if the pipeline never registered
                    // one (i.e. an older caller that predates T177).
                    let key = DefId::new(
                        CrateId::from_usize(0),
                        LocalDefId::from_usize(def_id.index()),
                    );
                    let empty_substs = Substitution::empty();
                    mir_bodies(key, &empty_substs)
                }
                MonoItem::DropGlue { ty } => drop_glue_body(*ty),
            };

            // Devirtualize generic-bound trait method calls
            // (`f.poll()` where `f: F: Trait`) against the *concrete* receiver
            // types that monomorphization has substituted. Each
            // `VirtualMethod` constant is rewritten in place to a direct
            // `Fn(def_id)` constant so the existing `scan_terminator` `Fn` arm
            // enqueues the impl and codegen sees a static call.
            let mut body = body;
            self.devirtualize(&mut body);
            self.fold_layout_intrinsics(&mut body);

            self.scan_body_for_refs(&body);
            // Mangle the symbol from the *same* identity that produced this
            // MonoItem. For functions that is the `(FnDefId, Substitution)`
            // pair: it uniquely identifies an instantiation, so the
            // definition and every call site that constructed the same
            // `MirConstKind::Fn(def, substs)` resolve to the same symbol —
            // while two distinct instantiations of the same generic fn
            // (e.g. `Option<i32>::unwrap` vs `Option<Option<i32>>::unwrap`)
            // get distinct symbols and no longer collide on the plain
            // `__glyim_fn_<id>`. The other families mint through their own
            // typed spellings (plan M5.3: one mangler, no
            // `format!("{item:?}")` Debug fallback).
            let symbol = match &item {
                MonoItem::Fn { def_id, substs } => Symbol::fn_symbol(*def_id, *substs),
                MonoItem::Const { def_id, substs } => Symbol::const_item(*def_id, *substs),
                MonoItem::Static { def_id } => Symbol::static_item(*def_id),
                MonoItem::DropGlue { ty } => Symbol::drop_glue(*ty),
            };
            let id = self.items.push(MonoItemData {
                item: item.clone(),
                body,
                symbol,
                // T124-PATCHED [PIPE-4]: look up the item's defining
                // module. `MonoItem::Fn/Static/Const` all carry a
                // LocalDefId (in their `def_id`); check against the
                // pipeline-supplied def_to_module map. Fall back to 0 when
                // the map is absent or the def isn't found (e.g. drop glue).
                source_module: match (&item, self.def_to_module) {
                    (MonoItem::Fn { def_id, .. }, Some(map)) => map
                        .get(&glyim_core::def_id::LocalDefId::from_usize(def_id.index()))
                        .copied()
                        .unwrap_or(0),
                    (MonoItem::Const { def_id, .. }, Some(map)) => map
                        .get(&glyim_core::def_id::LocalDefId::from_usize(def_id.index()))
                        .copied()
                        .unwrap_or(0),
                    (MonoItem::Static { def_id }, Some(map)) => map
                        .get(&glyim_core::def_id::LocalDefId::from_usize(def_id.index()))
                        .copied()
                        .unwrap_or(0),
                    _ => 0,
                },
            });
            self.cache.insert(item, id);
        }
    }

    fn scan_body_for_refs(&mut self, body: &glyim_mir::Body) {
        self.drop_locals.clear();

        for block in body.basic_blocks.iter() {
            for stmt in &block.statements {
                if let StatementKind::Assign(_, ref rvalue) = stmt.kind {
                    self.scan_rvalue(rvalue);
                }
            }
            self.scan_terminator(&block.terminator.kind, body);
        }

        let pending_drops: Vec<_> = std::mem::take(&mut self.drop_locals);
        for local_idx in pending_drops {
            let local_raw = local_idx.to_raw() as usize;
            if let Some(local_decl) = body.locals.get(glyim_mir::LocalIdx::from_usize(local_raw)) {
                let drop_ty = local_decl.ty;
                self.enqueue(MonoItem::DropGlue { ty: drop_ty });
            }
        }
    }

    /// Fold calls to the layout intrinsics (`mem::size_of::<T>()`,
    /// `align_of::<T>()`, `needs_drop::<T>()`) whose type argument became
    /// concrete during monomorphization.
    ///
    /// Lowering folds these when the call site already names a concrete type;
    /// in a generic body the type is a `Param` and the call survives to mono.
    /// After substitution the callee still names the empty `.g` stub, whose
    /// LLVM codegen returns an uninitialised value (the `Rc` layout read back
    /// as 1 instead of the real size). Replace the call with a constant
    /// assignment so both backends see the substituted layout.
    fn fold_layout_intrinsics(&self, body: &mut Arc<glyim_mir::Body>) {
        let Some(ty_ctx) = self.ty_ctx else {
            return;
        };
        let needs_fold = body.basic_blocks.iter().any(|b| {
            if let TerminatorKind::Call { func, .. } = &b.terminator.kind
                && let Operand::Constant(c) = func
                && let MirConstKind::Fn(def_id, _) = &c.kind
            {
                ty_ctx.const_fn_name(*def_id).is_some()
            } else {
                false
            }
        });
        if !needs_fold {
            return;
        }
        let body_mut = Arc::make_mut(body);
        let layout = glyim_layout::SimpleLayoutComputer::new(
            ty_ctx,
            glyim_core::primitives::TargetInfo::x86_64(),
        );
        for block in body_mut.basic_blocks.iter_mut() {
            let TerminatorKind::Call {
                func,
                destination,
                target,
                ..
            } = &block.terminator.kind
            else {
                continue;
            };
            let Some(next_block) = *target else {
                continue;
            };
            let Operand::Constant(c) = func else {
                continue;
            };
            let MirConstKind::Fn(def_id, _) = &c.kind else {
                continue;
            };
            let Some(name) = ty_ctx.const_fn_name(*def_id) else {
                continue;
            };
            let ty_arg = match ty_ctx.ty_kind(c.ty) {
                TyKind::FnDef(_, substs) => {
                    ty_ctx
                        .substitution_args(*substs)
                        .first()
                        .and_then(|a| match a {
                            GenericArg::Ty(t) => Some(*t),
                            _ => None,
                        })
                }
                _ => None,
            };
            let Some(t) = ty_arg else {
                continue;
            };
            if matches!(
                ty_ctx.ty_kind(t),
                TyKind::Param(_)
                    | TyKind::Infer(_)
                    | TyKind::Projection(_)
                    | TyKind::Unknown
                    | TyKind::Error(_)
            ) {
                continue;
            }
            let kind = match name {
                "needs_drop" => MirConstKind::Bool(ty_ctx.needs_drop(t)),
                "size_of" | "align_of" => {
                    let Ok(l) = layout.layout_of(t) else {
                        continue;
                    };
                    let n = if name == "align_of" {
                        l.align.as_u64()
                    } else {
                        l.size.as_u64()
                    };
                    MirConstKind::Uint(u128::from(n))
                }
                _ => continue,
            };
            let destination = destination.clone();
            let span = block.terminator.source_info.span;
            let ty = body_mut
                .locals
                .get(destination.local)
                .map_or(glyim_type::Ty::UNIT, |d| d.ty);
            block.statements.push(glyim_mir::Statement {
                kind: StatementKind::Assign(
                    destination,
                    Rvalue::Use(Operand::Constant(glyim_mir::MirConst { kind, ty, span })),
                ),
                source_info: glyim_mir::SourceInfo::new(span),
            });
            block.terminator.kind = TerminatorKind::Goto { target: next_block };
        }
    }

    /// Rewrite every `VirtualMethod` callee constant in `body` to a direct
    /// `Fn(def_id)` constant, resolving the impl function against the
    /// monomorphized (concrete) receiver type of the call's first argument.
    /// No-op when no type context is attached or when a receiver type cannot
    /// be recovered. After rewriting, `scan_terminator`'s `Fn` arm enqueues
    /// the resolved function automatically.
    fn devirtualize(&self, body: &mut Arc<glyim_mir::Body>) {
        let Some(ty_ctx) = self.ty_ctx else {
            return;
        };
        // T186-PATCHED [LOW-13]: pre-scan for a `VirtualMethod` constant.
        // `Arc::make_mut` deep-clones the whole Body when the refcount is
        // > 1, which is always true here — the mono cache shares Bodies
        // between callers. That clone was paid for *every* mono item even
        // though `VirtualMethod` is rare. Skip the clone (and the whole
        // pass) when nothing needs rewriting.
        let has_virtual_method = body.basic_blocks.iter().any(|b| {
            if let TerminatorKind::Call { func, .. } = &b.terminator.kind
                && let Operand::Constant(c) = func
            {
                return matches!(c.kind, MirConstKind::VirtualMethod { .. });
            }
            false
        });
        if !has_virtual_method {
            return;
        }
        let body_mut = Arc::make_mut(body);
        for block in body_mut.basic_blocks.iter_mut() {
            if let TerminatorKind::Call { func, args, .. } = &mut block.terminator.kind {
                let recv_ty = args.first().and_then(|a| match a {
                    Operand::Constant(c) => Some(c.ty),
                    Operand::Copy(p) | Operand::Move(p) => {
                        body_mut.locals.get(p.local).map(|d| d.ty)
                    }
                });
                if let Operand::Constant(c) = func {
                    if let MirConstKind::VirtualMethod {
                        trait_def_id,
                        method_name,
                        self_ty: explicit_self_ty,
                    } = c.kind
                    {
                        let self_ty_resolved = explicit_self_ty.or(recv_ty);
                        if let Some(fn_def_id) = self_ty_resolved.and_then(|rt| {
                            ty_ctx.resolve_trait_method(trait_def_id, rt, method_name)
                        }) {
                            // Pass the *concrete* receiver `Self` type as the
                            // method's substitution instead of an empty one.
                            // The body is already monomorphized (the MIR
                            // provider substitutes generic params before this
                            // runs), so the receiver type here is concrete.
                            // Without this, the resolved method was enqueued
                            // with empty substs and its own body kept a
                            // `Param`/`Self` type, which then ICEs at codegen
                            // (e.g. `f.poll()` inside `block_on<F>` leaving
                            // `Poll<Self::Output>` unresolved).
                            let self_ty = self_ty_resolved.map(|rt| match ty_ctx.ty_kind(rt) {
                                TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) => *inner,
                                _ => rt,
                            });
                            // The impl-level substitution is the receiver
                            // ADT's own generic arguments (matched to the
                            // impl's `<T, ..>` params). Injecting `Self`
                            // unconditionally produced a spurious 1-element
                            // subst for a *non-generic* impl (`impl Future for
                            // AddOneFuture`), which monomorphization then read
                            // as a used generic parameter and reported as an
                            // "unused generic parameter" post-mono warning.
                            // Non-generic receivers now get the empty subst.
                            let substs = match self_ty.and_then(|st| match ty_ctx.ty_kind(st) {
                                TyKind::Adt(_, s) => Some(*s),
                                _ => None,
                            }) {
                                Some(s) if !s.is_empty() => s,
                                _ => Substitution::empty(),
                            };
                            // Blanket impls on a non-ADT receiver
                            // (`impl<T: Send> IntoCode for T` called on an
                            // `i32`) have no ADT substitution to reuse, so the
                            // method kept its rigid `Param(T)` self type and
                            // codegen ICE'd in `fn_abi_of`. Align the method
                            // signature's receiver parameter against the
                            // concrete receiver type instead.
                            let substs = if substs.is_empty() {
                                match self_ty {
                                    Some(st) => {
                                        let param_idx = ty_ctx.fn_sig(fn_def_id).and_then(|sig| {
                                            let first = ty_ctx
                                                .substitution_args(sig.inputs)
                                                .first()
                                                .and_then(|a| match a {
                                                    GenericArg::Ty(t) => Some(*t),
                                                    _ => None,
                                                })?;
                                            let peeled = match ty_ctx.ty_kind(first) {
                                                TyKind::Ref(_, inner, _)
                                                | TyKind::RawPtr(inner, _) => *inner,
                                                _ => first,
                                            };
                                            match ty_ctx.ty_kind(peeled) {
                                                TyKind::Param(p) => Some(p.index),
                                                _ => None,
                                            }
                                        });
                                        match param_idx {
                                            Some(idx) if idx == 0 && !ty_ctx.is_unresolved(st) => {
                                                let mut args: Vec<GenericArg> = (0..=idx)
                                                    .map(|_| GenericArg::Ty(Ty::UNKNOWN))
                                                    .collect();
                                                args[idx as usize] = GenericArg::Ty(st);
                                                ty_ctx.intern_substitution(args)
                                            }
                                            _ => substs,
                                        }
                                    }
                                    None => substs,
                                }
                            } else {
                                substs
                            };
                            let fn_ty = ty_ctx.mk_ty(TyKind::FnDef(fn_def_id, substs));
                            *c = glyim_mir::MirConst {
                                kind: MirConstKind::Fn(fn_def_id, substs),
                                ty: fn_ty,
                                span: c.span,
                            };
                        }
                    }
                }
            }
        }
    }

    fn scan_rvalue(&mut self, rvalue: &Rvalue) {
        match rvalue {
            Rvalue::Use(operand) => self.scan_operand(operand),
            Rvalue::BinaryOp(_, operands) => {
                self.scan_operand(&operands[0]);
                self.scan_operand(&operands[1]);
            }
            Rvalue::UnaryOp(_, operand) => self.scan_operand(operand),
            Rvalue::Aggregate(_, operands) => {
                for operand in operands {
                    self.scan_operand(operand);
                }
            }
            Rvalue::Cast(_, operand, _) => self.scan_operand(operand),
            Rvalue::Repeat(operand, _) => self.scan_operand(operand),
            _ => {}
        }
    }

    fn scan_operand(&mut self, operand: &Operand) {
        if let Operand::Constant(mir_const) = operand {
            self.scan_const(mir_const);
        }
    }

    fn scan_const(&mut self, mir_const: &glyim_mir::MirConst) {
        match &mir_const.kind {
            MirConstKind::Fn(def_id, substs) => {
                // Script 672: extern fns first (no MIR body).
                if let Some(ty_ctx) = self.ty_ctx
                    && ty_ctx.extern_fn_name(*def_id).is_some()
                {
                    return;
                }
                // Script 589: builtin methods (`str::as_bytes`, `Vec::push`,
                // `Result::expect`, …) get synthetic `FnDefId`s in the
                // synthetic-builtin range at the top of the FnDefId space (see
                // `SYNTHETIC_FN_BASE`) with NO HIR body — they're codegen
                // intrinsics. Enqueueing them as mono items makes
                // `make_mir_body_provider` report
                // 'MIR body not found for a synthetic builtin'. Skip them; codegen
                // emits the intrinsic directly.
                if is_builtin_fn_id(*def_id) {
                    return;
                }
                // Session 14 fix: value-position `Fn` constants (e.g.
                // `let f: fn(i32,i32)->i32 = add;`) are lowered to an
                // `Rvalue::Use(Constant(Fn(..)))` *statement* — they never
                // appear inside a `Call` terminator, so `scan_terminator`'s
                // `Call` arm never sees them and the callee's body is never
                // enqueued (undefined `__glyim_fn_<id>` at link). Enqueue
                // directly here whenever the substitution carried by the
                // constant's `FnDef` type is fully monomorphic (no
                // `Param`/`Bound`/`Projection`/`Infer` heads), so
                // un-instantiated generic call constants still bail out as
                // before. For `Call`-position constants, `mir_const.ty`'s
                // `FnDef` substitution is the instantiated one and the
                // enqueue is idempotent with `scan_terminator::Call`'s
                // direct enqueue (`seen` deduplicates).
                let resolved_substs = match self.ty_ctx {
                    Some(ty_ctx) => match ty_ctx.ty_kind(mir_const.ty) {
                        TyKind::FnDef(_, s) => *s,
                        _ => *substs,
                    },
                    None => *substs,
                };
                let is_concrete = match self.ty_ctx {
                    Some(ty_ctx) => !ty_ctx.substitution_args(resolved_substs).iter().any(|arg| {
                        matches!(
                            arg,
                            &glyim_type::GenericArg::Ty(t)
                                if matches!(
                                    *ty_ctx.ty_kind(t),
                                    TyKind::Param(_)
                                        | TyKind::Bound(_, _)
                                        | TyKind::Projection(_)
                                        | TyKind::Infer(_)
                                )
                        )
                    }),
                    None => true,
                };
                if is_concrete {
                    self.enqueue(MonoItem::Fn {
                        def_id: *def_id,
                        substs: resolved_substs,
                    });
                }
            }
            // PR1: a `VTable` constant references every impl method of the
            // trait for the concrete type. Enqueue each resolved method so
            // its body is in the mono set for GAM's vtable materialization
            // (LLVM rejects `VTable` cleanly; enqueuing is harmless there).
            // `DynMethod` callees deliberately do NOT resolve here: their
            // concrete type is only known from the runtime vtable.
            MirConstKind::VTable {
                trait_def_id,
                concrete_ty,
                substs,
            } => {
                if let Some(ty_ctx) = self.ty_ctx {
                    let method_names: Vec<glyim_core::interner::Name> = ty_ctx
                        .trait_def(*trait_def_id)
                        .map(|def| def.methods.iter().map(|m| m.name).collect())
                        .unwrap_or_default();
                    let concrete_substs = match ty_ctx.ty_kind(*concrete_ty) {
                        TyKind::Adt(_, s) if !s.is_empty() => *s,
                        _ => *substs,
                    };
                    for method_name in method_names {
                        if let Some(fn_def_id) =
                            ty_ctx.resolve_trait_method(*trait_def_id, *concrete_ty, method_name)
                            && !is_builtin_fn_id(fn_def_id)
                        {
                            self.enqueue(MonoItem::Fn {
                                def_id: fn_def_id,
                                substs: concrete_substs,
                            });
                        }
                    }
                }
            }
            MirConstKind::DynMethod { .. } => {}
            // ConstRef constants are materialized by the backend as zero-
            // initialized globals (`__glyim_const_{id}`); full const
            // evaluation/lowering is a follow-up, so we do not enqueue a
            // `MonoItem::Const` (which would require a lowered const body)
            // for value-namespace const references yet.
            MirConstKind::ConstRef(_, _) => {}
            MirConstKind::StaticRef {
                def_id: _, init, ..
            } => {
                // Don't enqueue `MonoItem::Static` here: statics have no
                // lowered MIR body (typeck never registers one — only
                // function bodies go through `thir_bodies`), and codegen
                // emits the `__glyim_static_<id>` global lazily on the
                // first `lower_const(StaticRef)` it sees.
                //
                // Do recurse into the initializer though: a
                // `static F: fn(..) = some_fn;` folds `some_fn` into `init`
                // as `MirConstKind::Fn(some_fn, [])`, and `some_fn`'s body
                // must be enqueued or the emitted global references an
                // undefined `__glyim_fn_<id>` at link.
                self.scan_const(init);
            }
            _ => {}
        }
    }

    fn scan_terminator(&mut self, kind: &TerminatorKind, body: &glyim_mir::Body) {
        match kind {
            TerminatorKind::Call { func, args, .. } => {
                // Instantiate the callee from the substitution carried by the
                // callee constant's `FnDef` type. That substitution is produced
                // by the type-checker's generic-call instantiation, which sets
                // the `FnRef` node's type to e.g. `FnDef(id, [i32])`; it is
                // therefore already a correctly-interned `Substitution` shared
                // with the type context. Reading it here (rather than from the
                // callee constant's own, usually-empty `substs` field, or from
                // a freshly-interned substitution) is what lets generic
                // functions such as `id<T>` / `block_on<F: Future>` be
                // monomorphized, closing the single-await `TyKind::Error`
                // codegen gap.
                if let Operand::Constant(mir_const) = func {
                    if let MirConstKind::Fn(def_id, _) = &mir_const.kind {
                        // Script 589: builtin-method calls have no HIR body;
                        // codegen lowers them as intrinsics directly.
                        if is_builtin_fn_id(*def_id) {
                            return;
                        }
                        let substs = match self.ty_ctx {
                            Some(ty_ctx) => match ty_ctx.ty_kind(mir_const.ty) {
                                TyKind::FnDef(_, s) => {
                                    if let Some(Some(arg0)) = args.first().map(|a| match a {
                                        Operand::Constant(c) => Some(c.ty),
                                        Operand::Copy(p) | Operand::Move(p) => {
                                            body.locals.get(p.local).map(|d| d.ty)
                                        }
                                    }) {
                                        let _ = ty_ctx.ty_kind(arg0);
                                    }
                                    // Guard against un-instantiated generic
                                    // calls: if the callee's `FnDef` substitution
                                    // still contains a `Param` (the type-checker
                                    // did not instantiate the call, e.g. an
                                    // `async fn` whose future type was left
                                    // generic), feeding it into monomorphization
                                    // corrupts the body with a leftover `Param`
                                    // that ICEs at codegen ("TyKind::Param
                                    // reached LLVM codegen"). Treat such calls
                                    // as monomorphic (empty substs) instead.
                                    let has_param = ty_ctx
                                        .substitution_args(*s)
                                        .iter()
                                        .any(|arg| {
                                            matches!(
                                                arg,
                                                &glyim_type::GenericArg::Ty(t)
                                                    if matches!(*ty_ctx.ty_kind(t), TyKind::Param(_))
                                            )
                                        });
                                    if has_param { Substitution::empty() } else { *s }
                                }
                                _ => Substitution::empty(),
                            },
                            // No type context (unit tests): `scan_const` below
                            // already enqueues `Fn` items with the constant's
                            // own (empty for monomorphic fns) substitution, so
                            // fall back to empty here.
                            None => Substitution::empty(),
                        };
                        self.enqueue(MonoItem::Fn {
                            def_id: *def_id,
                            substs,
                        });
                    }
                }
                self.scan_operand(func);
                for arg in args {
                    self.scan_operand(arg);
                }
            }
            TerminatorKind::Drop { place, .. } => {
                self.drop_locals.push(place.local);
                // Enqueue the type's `Drop::drop`. Codegen's `Drop` lowering
                // passes that function's address to `glyim_drop_in_place`, so
                // its body must be emitted or the link fails with an
                // undefined `__glyim_fn_<id>`.
                if let Some(ty_ctx) = self.ty_ctx
                    && let Some(local_decl) = body.locals.get(place.local)
                {
                    let mut ty = local_decl.ty;
                    for proj in &place.projection {
                        match proj {
                            glyim_mir::ProjectionElem::Field(idx) => {
                                if let glyim_type::TyKind::Adt(adt_id, _) = ty_ctx.ty_kind(ty)
                                    && let Some(def) = ty_ctx.adt_def(*adt_id)
                                {
                                    ty = def
                                        .fields
                                        .get(glyim_type::FieldIdx::from_usize(idx.index()))
                                        .map_or(ty, |f| f.ty);
                                }
                            }
                            glyim_mir::ProjectionElem::Deref => {
                                ty = match ty_ctx.ty_kind(ty) {
                                    glyim_type::TyKind::Ref(_, inner, _)
                                    | glyim_type::TyKind::RawPtr(inner, _) => *inner,
                                    _ => ty,
                                };
                            }
                            _ => break,
                        }
                    }
                    if let Some(drop_fn) = ty_ctx.drop_method_for(ty) {
                        self.enqueue(MonoItem::Fn {
                            def_id: drop_fn,
                            substs: ty_ctx.drop_method_substs(ty),
                        });
                    }
                }
            }
            TerminatorKind::SwitchInt { discr, .. } => self.scan_operand(discr),
            TerminatorKind::Assert { cond, .. } => self.scan_operand(cond),
            _ => {}
        }
    }

    /// items.
    #[must_use]
    pub fn items(&self) -> &[MonoItemData] {
        self.items.as_slice()
    }

    /// `item_count`.
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// `cache_len`.
    #[must_use]
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// lookup.
    #[must_use]
    pub fn lookup(&self, item: &MonoItem) -> Option<MonoItemId> {
        self.cache.get(item).copied()
    }

    /// Apply polymorphization to all collected mono items and deduplicate identical instantiations.
    ///
    /// This should be called after `collect` finishes and before codegen. It uses the
    /// `polymorphize` module (already present in `glyim-lower`) to analyse which generic
    /// parameters are actually used by each MIR body, shrink substitutions accordingly, and
    /// merge duplicate items so that codegen only sees unique instantiations.
    pub fn polymorphize_and_deduplicate(&mut self, ctx: &mut TyCtxMut) {
        if self.items.is_empty() {
            return;
        }
        // T101-PATCHED [LOW-10]: pass the pre-subst body map so
        // `analyze_used_params` sees the *unsubstituted* MIR (with
        // `TyKind::Param` locals). Without this, the analysis reports
        // all-false and the dedup merges every instantiation of the same
        // generic fn.
        let deduped = crate::polymorphize::deduplicate_with_pre_subst(
            ctx,
            self.items.as_slice(),
            self.pre_subst_bodies,
        );
        self.items = IndexVec::new();
        self.cache.clear();
        for data in deduped {
            let item = data.item.clone();
            let id = self.items.push(data);
            self.cache.insert(item, id);
        }
    }
}

impl Default for MonoCtx<'_> {
    fn default() -> Self {
        Self::new()
    }
}
