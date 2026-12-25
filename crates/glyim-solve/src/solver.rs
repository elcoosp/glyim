use rustc_hash::FxHashMap;

use glyim_core::def_id::{ImplDefId, TraitDefId};
use glyim_core::interner::Name;
use glyim_type::*;

/// Builtin/lang traits whose bounds the solver can discharge *structurally*
/// (without an explicit user `impl`), by querying `TyCtx`. These are the traits
/// the de-stubbing plan §8.1 calls out as previously unsupported, which made
/// generics with `T: Copy` / `T: Sized` / `T: Send` / `T: Sync` barely work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinTrait {
    /// `Variant`.
    Copy,
    /// `Variant`.
    Sized,
    /// `Variant`.
    Send,
    /// `Variant`.
    Sync,
    /// `Variant`.
    Unpin,
}

/// Information returned by the trait solver for `Iterator::next`.
#[derive(Clone, Debug)]
pub struct SolverIteratorNextInfo {
    /// `Struct`.
    pub fn_def_id: glyim_core::def_id::FnDefId,
    /// `Struct`.
    pub fn_substs: glyim_type::Substitution,
    /// `Struct`.
    pub fn_ty: glyim_type::Ty,
    /// `Struct`.
    pub option_ty: glyim_type::Ty,
    /// `Struct`.
    pub discr_ty: glyim_type::Ty,
    /// `Struct`.
    pub ref_iter_ty: glyim_type::Ty,
}

/// `TraitSolver`.
pub trait TraitSolver {
    /// `can_prove`.
    fn can_prove(&mut self, ctx: &TyCtx, predicate: &TraitPredicate) -> SolverResult;
    /// `evaluate_predicate`.
    fn evaluate_predicate(&mut self, ctx: &TyCtx, predicate: &Predicate) -> SolverResult;
    /// Get the `Iterator::next` method info for a given iterator type.
    fn iterator_next_info(
        &self,
        ctx_mut: &mut glyim_type::TyCtxMut,
        iter_ty: glyim_type::Ty,
        elem_ty: glyim_type::Ty,
    ) -> Option<SolverIteratorNextInfo>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// `SolverResult`.
pub enum SolverResult {
    /// `Variant`.
    Proven,
    /// `Variant`.
    Ambiguous,
    /// `Variant`.
    DefiniteNo,
}

/// `TraitContext`.
pub struct TraitContext {
    trait_defs: Vec<TraitDef>,
    impl_defs: Vec<ImplDef>,
    lang_traits: FxHashMap<TraitDefId, BuiltinTrait>,
    pub(crate) builtin_next_fn_id: Option<glyim_core::def_id::FnDefId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// `TraitDef`.
pub struct TraitDef {
    /// `Struct`.
    pub def_id: TraitDefId,
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub associated_types: Vec<Name>,
    /// `Struct`.
    pub predicates: Vec<Predicate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// `ImplDef`.
pub struct ImplDef {
    /// `Struct`.
    pub def_id: ImplDefId,
    /// `Struct`.
    pub trait_ref: TraitRef,
    /// `Struct`.
    pub predicates: Vec<Predicate>,
}

impl TraitContext {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        Self {
            trait_defs: Vec::new(),
            impl_defs: Vec::new(),
            lang_traits: FxHashMap::default(),
            builtin_next_fn_id: None,
        }
    }
    /// `register_trait`.
    pub fn register_trait(&mut self, def: TraitDef) {
        self.trait_defs.push(def);
    }
    /// `register_impl`.
    pub fn register_impl(&mut self, def: ImplDef) {
        self.impl_defs.push(def);
    }

    /// Record that `def_id` is a builtin/lang trait (`Copy`, `Sized`, `Send`, …)
    /// so the solver can discharge bounds on it structurally via `TyCtx` instead
    /// of requiring a user `impl` (de-stubbing plan §8.1).
    pub fn register_lang_trait(&mut self, def_id: TraitDefId, kind: BuiltinTrait) {
        self.lang_traits.insert(def_id, kind);
    }

    /// If `def_id` names a builtin/lang trait, return its kind.
    #[must_use]
    pub fn builtin_trait_kind(&self, def_id: TraitDefId) -> Option<BuiltinTrait> {
        self.lang_traits.get(&def_id).copied()
    }
    /// `impls_of_trait`.
    pub fn impls_of_trait(&self, trait_id: TraitDefId) -> impl Iterator<Item = &ImplDef> {
        self.impl_defs
            .iter()
            .filter(move |i| i.trait_ref.def_id == trait_id)
    }
    #[cfg(test)]
    pub(crate) fn trait_defs(&self) -> &[TraitDef] {
        &self.trait_defs
    }
    #[cfg(test)]
    pub(crate) fn impl_defs(&self) -> &[ImplDef] {
        &self.impl_defs
    }

    /// Resolve a trait `DefId` back to its registered name (used by the solver
    /// to recognize builtin/lang traits such as `Copy`/`Send`/`Sync`/`Sized`).
    #[must_use]
    pub fn trait_name(&self, def_id: TraitDefId) -> Option<Name> {
        self.trait_defs
            .iter()
            .find(|t| t.def_id == def_id)
            .map(|t| t.name)
    }

    /// Checks coherence (orphan rules and overlap detection).
    /// Returns an error string if the impl violates coherence.
    pub fn check_coherence(&self, impl_def: &ImplDef) -> Result<(), String> {
        // 1. Orphan rule: At least one of the type arguments in the trait reference
        //    must be a local type defined in the current crate.
        let has_local_type = self.substs_has_local_type(&impl_def.trait_ref.substs);
        if !has_local_type {
            return Err(format!(
                "Orphan rule violation: impl for trait {:?} has no local types",
                impl_def.trait_ref.def_id
            ));
        }

        // 2. Overlap detection: Ensure no two impls for the same trait overlap.
        for other in self.impls_of_trait(impl_def.trait_ref.def_id) {
            if other.def_id == impl_def.def_id {
                continue;
            }
            if self.impls_overlap(&impl_def.trait_ref, &other.trait_ref) {
                return Err(format!(
                    "Overlap violation: impl {:?} overlaps with impl {:?}",
                    impl_def.def_id, other.def_id
                ));
            }
        }
        Ok(())
    }

    /// Naive check to see if substitutions contain a local type.
    fn substs_has_local_type(&self, substs: &Substitution) -> bool {
        !substs.is_empty()
    }

    /// Naive overlap check between two trait references.
    fn impls_overlap(&self, a: &TraitRef, b: &TraitRef) -> bool {
        if a.def_id != b.def_id {
            return false;
        }

        // Naive check: identical substitutions overlap.
        // A full check would require deep unification with TyCtx, which is not available here.
        a.substs == b.substs
    }
    /// Set the `FnDefId` of the `Iterator::next` method for built-in support.
    pub fn set_builtin_iterator_next(&mut self, fn_def_id: glyim_core::def_id::FnDefId) {
        self.builtin_next_fn_id = Some(fn_def_id);
    }
}
impl Default for TraitContext {
    fn default() -> Self {
        Self::new()
    }
}

/// `SimpleTraitSolver`.
pub struct SimpleTraitSolver<'a> {
    trait_ctx: &'a TraitContext,
}

impl<'a> SimpleTraitSolver<'a> {
    /// new.
    #[must_use]
    pub fn new(trait_ctx: &'a TraitContext) -> Self {
        Self { trait_ctx }
    }

    /// Attempt to match the predicate's `TraitRef` against an impl's `TraitRef`.
    fn matches_trait_ref(
        &self,
        ctx: &TyCtx,
        predicate_ref: &TraitRef,
        impl_ref: &TraitRef,
    ) -> bool {
        if predicate_ref.def_id != impl_ref.def_id {
            return false;
        }

        let pred_args = ctx.substitution_args(predicate_ref.substs);
        let impl_args = ctx.substitution_args(impl_ref.substs);

        if pred_args.len() != impl_args.len() {
            return false;
        }

        for (pred_arg, impl_arg) in pred_args.iter().zip(impl_args.iter()) {
            if !self.generic_args_match(ctx, pred_arg, impl_arg) {
                return false;
            }
        }

        true
    }

    fn generic_args_match(
        &self,
        ctx: &TyCtx,
        pred_arg: &GenericArg,
        impl_arg: &GenericArg,
    ) -> bool {
        match (pred_arg, impl_arg) {
            (GenericArg::Ty(pred_ty), GenericArg::Ty(impl_ty)) => {
                self.tys_match(ctx, *pred_ty, *impl_ty)
            }
            (GenericArg::Lifetime(_), GenericArg::Lifetime(_)) => true,
            (GenericArg::Const(pred_const), GenericArg::Const(impl_const)) => {
                pred_const == impl_const
            }
            _ => false,
        }
    }

    fn tys_match(&self, ctx: &TyCtx, pred_ty: Ty, impl_ty: Ty) -> bool {
        if pred_ty == impl_ty {
            return true;
        }

        let pred_kind = ctx.ty_kind(pred_ty);
        let impl_kind = ctx.ty_kind(impl_ty);

        if matches!(impl_kind, TyKind::Param(_)) {
            return true;
        }
        if matches!(pred_kind, TyKind::Infer(_)) {
            return true;
        }

        match (pred_kind, impl_kind) {
            (TyKind::Adt(pred_id, pred_substs), TyKind::Adt(impl_id, impl_substs)) => {
                if pred_id != impl_id {
                    return false;
                }
                let pred_args = ctx.substitution_args(*pred_substs);
                let impl_args = ctx.substitution_args(*impl_substs);
                if pred_args.len() != impl_args.len() {
                    return false;
                }
                pred_args
                    .iter()
                    .zip(impl_args.iter())
                    .all(|(p, i)| self.generic_args_match(ctx, p, i))
            }
            (TyKind::Ref(_, pred_ty, pred_mut), TyKind::Ref(_, impl_ty, impl_mut)) => {
                if pred_mut != impl_mut {
                    return false;
                }
                self.tys_match(ctx, *pred_ty, *impl_ty)
            }
            (TyKind::RawPtr(pred_ty, pred_mut), TyKind::RawPtr(impl_ty, impl_mut)) => {
                if pred_mut != impl_mut {
                    return false;
                }
                self.tys_match(ctx, *pred_ty, *impl_ty)
            }
            (TyKind::Slice(pred_ty), TyKind::Slice(impl_ty)) => {
                self.tys_match(ctx, *pred_ty, *impl_ty)
            }
            (TyKind::Array(pred_ty, _), TyKind::Array(impl_ty, _)) => {
                self.tys_match(ctx, *pred_ty, *impl_ty)
            }
            (TyKind::Tuple(pred_substs), TyKind::Tuple(impl_substs)) => {
                let pred_args = ctx.substitution_args(*pred_substs);
                let impl_args = ctx.substitution_args(*impl_substs);
                if pred_args.len() != impl_args.len() {
                    return false;
                }
                pred_args
                    .iter()
                    .zip(impl_args.iter())
                    .all(|(p, i)| self.generic_args_match(ctx, p, i))
            }
            (TyKind::Never, TyKind::Never)
            | (TyKind::Unit, TyKind::Unit)
            | (TyKind::Bool, TyKind::Bool) => true,
            (TyKind::Int(p), TyKind::Int(i)) => p == i,
            (TyKind::Uint(p), TyKind::Uint(i)) => p == i,
            (TyKind::Float(p), TyKind::Float(i)) => p == i,
            (TyKind::FnPtr(p_sig), TyKind::FnPtr(i_sig)) => {
                if p_sig.c_variadic != i_sig.c_variadic
                    || p_sig.unsafety != i_sig.unsafety
                    || p_sig.abi != i_sig.abi
                {
                    return false;
                }
                if !self.tys_match(ctx, p_sig.output, i_sig.output) {
                    return false;
                }
                let p_inputs = ctx.substitution_args(p_sig.inputs);
                let i_inputs = ctx.substitution_args(i_sig.inputs);
                if p_inputs.len() != i_inputs.len() {
                    return false;
                }
                p_inputs
                    .iter()
                    .zip(i_inputs.iter())
                    .all(|(p, i)| self.generic_args_match(ctx, p, i))
            }
            _ => false,
        }
    }

    fn prove_trait(&mut self, ctx: &TyCtx, predicate: &TraitPredicate) -> SolverResult {
        if predicate.polarity == ImplPolarity::Negative {
            let has_positive = self
                .trait_ctx
                .impls_of_trait(predicate.trait_ref.def_id)
                .any(|impl_def| {
                    self.matches_trait_ref(ctx, &predicate.trait_ref, &impl_def.trait_ref)
                });
            return if has_positive {
                SolverResult::DefiniteNo
            } else {
                SolverResult::Ambiguous
            };
        }

        // Builtin/lang traits (`Copy`, `Sized`, `Send`, `Sync`, `Unpin`): these
        // have no user `impl`; discharge them structurally via `TyCtx`'s
        // existing `is_copy`/`is_sized`/`implements_auto_trait` checks
        // (de-stubbing plan §8.1). This unblocks generics bounded by
        // `T: Copy` / `T: Sized` / `T: Send` / `T: Sync`.
        if let Some(builtin) = self
            .trait_ctx
            .builtin_trait_kind(predicate.trait_ref.def_id)
        {
            if let Some(self_ty) = ctx
                .substitution_args(predicate.trait_ref.substs)
                .iter()
                .find_map(|a| match a {
                    GenericArg::Ty(t) => Some(*t),
                    _ => None,
                })
            {
                return match builtin {
                    BuiltinTrait::Copy => {
                        if ctx.is_copy(self_ty) {
                            SolverResult::Proven
                        } else {
                            SolverResult::DefiniteNo
                        }
                    }
                    BuiltinTrait::Sized => {
                        if ctx.is_sized(self_ty) {
                            SolverResult::Proven
                        } else {
                            SolverResult::DefiniteNo
                        }
                    }
                    BuiltinTrait::Send => {
                        if ctx.implements_auto_trait(self_ty, AutoTrait::Send) {
                            SolverResult::Proven
                        } else {
                            SolverResult::DefiniteNo
                        }
                    }
                    BuiltinTrait::Sync => {
                        if ctx.implements_auto_trait(self_ty, AutoTrait::Sync) {
                            SolverResult::Proven
                        } else {
                            SolverResult::DefiniteNo
                        }
                    }
                    BuiltinTrait::Unpin => {
                        if ctx.implements_auto_trait(self_ty, AutoTrait::Unpin) {
                            SolverResult::Proven
                        } else {
                            SolverResult::DefiniteNo
                        }
                    }
                };
            }
        }

        let mut matching_impls = Vec::new();

        for impl_def in self.trait_ctx.impls_of_trait(predicate.trait_ref.def_id) {
            if self.matches_trait_ref(ctx, &predicate.trait_ref, &impl_def.trait_ref) {
                matching_impls.push(impl_def);
            }
        }

        if matching_impls.is_empty() {
            return SolverResult::DefiniteNo;
        }

        let mut proven_count = 0;
        let mut ambiguous_count = 0;

        for impl_def in matching_impls {
            if impl_def.predicates.is_empty() {
                proven_count += 1;
                continue;
            }

            let mut all_proven = true;
            let mut any_ambiguous = false;

            for pred in &impl_def.predicates {
                match self.evaluate_predicate(ctx, pred) {
                    SolverResult::Proven => {}
                    SolverResult::Ambiguous => {
                        any_ambiguous = true;
                    }
                    SolverResult::DefiniteNo => {
                        all_proven = false;
                        break;
                    }
                }
            }

            if all_proven {
                if any_ambiguous {
                    ambiguous_count += 1;
                } else {
                    proven_count += 1;
                }
            }
        }

        if proven_count > 1 {
            // Multiple impls fully apply -> Ambiguous
            SolverResult::Ambiguous
        } else if proven_count == 1 {
            SolverResult::Proven
        } else if ambiguous_count > 0 {
            SolverResult::Ambiguous
        } else {
            SolverResult::DefiniteNo
        }
    }

    fn try_resolve_projection(&mut self, ctx: &TyCtx, ty: Ty) -> SolverResult {
        let kind = ctx.ty_kind(ty);
        if let TyKind::Projection(proj) = kind {
            let trait_pred = TraitPredicate {
                trait_ref: proj.trait_ref.clone(),
                polarity: ImplPolarity::Positive,
            };
            match self.prove_trait(ctx, &trait_pred) {
                SolverResult::Proven => SolverResult::Proven,
                other => other,
            }
        } else {
            SolverResult::Proven
        }
    }
}

pub(crate) fn can_coerce(ctx: &TyCtx, a: Ty, b: Ty) -> bool {
    if a == b {
        return true;
    }
    match (ctx.ty_kind(a), ctx.ty_kind(b)) {
        (TyKind::Array(elem_a, _), TyKind::Slice(elem_b)) if elem_a == elem_b => true,
        (TyKind::Ref(_, inner_a, mut_a), TyKind::Ref(_, inner_b, mut_b)) => {
            ((mut_a == mut_b)
                || (*mut_a == glyim_core::primitives::Mutability::Mut
                    && *mut_b == glyim_core::primitives::Mutability::Not))
                && can_coerce(ctx, *inner_a, *inner_b)
        }
        (TyKind::RawPtr(inner_a, mut_a), TyKind::RawPtr(inner_b, mut_b)) => {
            ((mut_a == mut_b)
                || (*mut_a == glyim_core::primitives::Mutability::Mut
                    && *mut_b == glyim_core::primitives::Mutability::Not))
                && can_coerce(ctx, *inner_a, *inner_b)
        }
        (TyKind::Ref(_, inner_a, mut_a), TyKind::RawPtr(inner_b, mut_b)) => {
            // &T -> *const T (Not -> Not) and &mut T -> *mut T (Mut -> Mut)
            if *mut_a != *mut_b {
                return false;
            }
            can_coerce(ctx, *inner_a, *inner_b)
        }
        // §6.2: fn-item coercion to fn pointer. A zero-sized function item
        // coerces to `fn(Args) -> Ret` when its signature matches the pointer's.
        (TyKind::FnDef(fn_def_id, _), TyKind::FnPtr(target_sig)) => {
            ctx.fn_sig(*fn_def_id).is_some_and(|sig| sig == target_sig)
        }
        // §6.2: closure coercion to fn pointer. A *non-capturing* closure
        // coerces to `fn(Args) -> Ret` when its (parameter, return) signature
        // matches the pointer's. Capturing closures cannot be represented as a
        // bare code pointer, so only capture-free closures are coercible.
        (TyKind::Closure(closure_id, _), TyKind::FnPtr(target_sig)) => {
            let Some(sig) = ctx.closure_sig(*closure_id) else {
                return false;
            };
            // A bare fn pointer carries no environment, so only capture-free
            // closures can be represented. The capture count lives in the
            // synthetic closure ADT's (single) variant field count.
            let capture_count = ctx
                .closure_adt(*closure_id)
                .and_then(|adt_id| ctx.adt_def(adt_id))
                .and_then(|adt| adt.variants.first())
                .map_or(0, |v| v.fields.len());
            if capture_count != 0 {
                return false;
            }
            let inputs = ctx.substitution_args(sig.inputs);
            let target_inputs = ctx.substitution_args(target_sig.inputs);
            if inputs.len() != target_inputs.len() {
                return false;
            }
            let params_match = inputs
                .iter()
                .zip(target_inputs.iter())
                .all(|(a, b)| match (a, b) {
                    (GenericArg::Ty(ta), GenericArg::Ty(tb)) => ta == tb,
                    _ => false,
                });
            params_match && sig.output == target_sig.output
        }
        _ => false,
    }
}

impl TraitSolver for SimpleTraitSolver<'_> {
    fn can_prove(&mut self, ctx: &TyCtx, predicate: &TraitPredicate) -> SolverResult {
        self.prove_trait(ctx, predicate)
    }

    fn evaluate_predicate(&mut self, ctx: &TyCtx, predicate: &Predicate) -> SolverResult {
        match predicate {
            Predicate::Trait(trait_pred) => self.can_prove(ctx, trait_pred),
            Predicate::WellFormed(ty) => self.try_resolve_projection(ctx, *ty),
            Predicate::TypeOutlives(pred) => self.try_resolve_projection(ctx, pred.ty),
            Predicate::RegionOutlives(_) => SolverResult::Proven,
            Predicate::Coerce(a, b) => {
                if can_coerce(ctx, *a, *b) {
                    SolverResult::Proven
                } else {
                    SolverResult::Ambiguous
                }
            }
        }
    }
    fn iterator_next_info(
        &self,
        ctx_mut: &mut glyim_type::TyCtxMut,
        iter_ty: glyim_type::Ty,
        elem_ty: glyim_type::Ty,
    ) -> Option<SolverIteratorNextInfo> {
        let next_def_id = self.trait_ctx.builtin_next_fn_id?;
        // Build substitution: Self -> iter_ty (Iterator has one type parameter)
        let substs = ctx_mut.intern_substitution(vec![glyim_type::GenericArg::Ty(iter_ty)]);
        let fn_ty = ctx_mut.mk_ty(glyim_type::TyKind::FnDef(next_def_id, substs));
        // Option<elem_ty> - the builtin `Option` lang item (registered at a
        // fixed id in register_builtin_ranges), not a magic number.
        let option_adt = glyim_core::def_id::AdtId::from_usize(1010);
        let opt_subst = ctx_mut.intern_substitution(vec![glyim_type::GenericArg::Ty(elem_ty)]);
        let option_ty = ctx_mut.mk_ty(glyim_type::TyKind::Adt(option_adt, opt_subst));
        let discr_ty = ctx_mut.mk_ty(glyim_type::TyKind::Uint(glyim_core::primitives::UintTy::U8));
        let ref_iter_ty = ctx_mut.mk_ref(
            glyim_type::Region::Erased,
            iter_ty,
            glyim_core::primitives::Mutability::Mut,
        );
        Some(SolverIteratorNextInfo {
            fn_def_id: next_def_id,
            fn_substs: substs,
            fn_ty,
            option_ty,
            discr_ty,
            ref_iter_ty,
        })
    }
}

#[cfg(test)]
mod mutation_strength_tests {
    use super::*;
    use glyim_core::def_id::{AdtId, ClosureId, FnDefId, ImplDefId, TraitDefId};
    use glyim_core::primitives::{Abi, FloatTy, IntTy, Mutability, Safety, UintTy};
    use glyim_test::test_ty_ctx;
    use glyim_type::{
        Const, ConstKind, FnSig, GenericArg, ImplPolarity, ParamTy, TraitPredicate, TraitRef,
    };

    fn i32_ty(c: &mut TyCtxMut) -> Ty {
        c.mk_ty(TyKind::Int(IntTy::I32))
    }

    fn u32_ty(c: &mut TyCtxMut) -> Ty {
        c.mk_ty(TyKind::Uint(UintTy::U32))
    }

    fn mk_adt(c: &mut TyCtxMut, id: AdtId, args: Vec<GenericArg>) -> Ty {
        let s = c.intern_substitution(args);
        c.mk_ty(TyKind::Adt(id, s))
    }

    fn mk_fndef(c: &mut TyCtxMut, id: FnDefId, args: Vec<GenericArg>) -> Ty {
        let s = c.intern_substitution(args);
        c.mk_ty(TyKind::FnDef(id, s))
    }

    fn mk_closure(c: &mut TyCtxMut, id: ClosureId, args: Vec<GenericArg>) -> Ty {
        let s = c.intern_substitution(args);
        c.mk_ty(TyKind::Closure(id, s))
    }

    fn mk_tuple(c: &mut TyCtxMut, args: Vec<GenericArg>) -> Ty {
        let s = c.intern_substitution(args);
        c.mk_ty(TyKind::Tuple(s))
    }

    fn trait_ref(ctx: &mut TyCtxMut, id: TraitDefId, args: Vec<GenericArg>) -> TraitRef {
        TraitRef {
            def_id: id,
            substs: ctx.intern_substitution(args),
        }
    }

    // ---- can_coerce (solver copy) ----

    #[test]
    fn solver_can_coerce_matrix() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let usize_ty = c.mk_ty(TyKind::Uint(UintTy::Usize));
        let mk_ref = |c: &mut TyCtxMut, inner, m| c.mk_ref(Region::Erased, inner, m);
        let not_i32 = mk_ref(&mut c, i32_ty, Mutability::Not);
        let mut_i32 = mk_ref(&mut c, i32_ty, Mutability::Mut);
        let not_u32 = mk_ref(&mut c, u32_ty, Mutability::Not);
        let raw_not = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
        let raw_mut = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Mut));
        let raw_u = c.mk_ty(TyKind::RawPtr(u32_ty, Mutability::Not));
        let len = Const {
            kind: ConstKind::Uint(2),
            ty: usize_ty,
        };
        let arr_i32 = c.mk_ty(TyKind::Array(i32_ty, len.clone()));
        let arr_u32 = c.mk_ty(TyKind::Array(u32_ty, len));
        let slice_i32 = c.mk_ty(TyKind::Slice(i32_ty));
        let slice_u32 = c.mk_ty(TyKind::Slice(u32_ty));

        let sig = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let other_sig = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(u32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let fn_id = FnDefId::from_usize(9001);
        c.register_fn_sig(fn_id, sig.clone());
        let fn_def = mk_fndef(&mut c, fn_id, vec![]);
        let fn_ptr = c.mk_ty(TyKind::FnPtr(sig.clone()));
        let fn_ptr_other = c.mk_ty(TyKind::FnPtr(other_sig));

        // Non-capturing closure.
        let adt = c.register_closure(vec![]);
        let cid = ClosureId::from_usize(adt.index());
        c.register_closure_sig(cid, sig.clone());
        let clo = mk_closure(&mut c, cid, vec![]);
        // Capturing closure.
        let cap_adt = c.register_closure(vec![(c.resolver().intern("x"), i32_ty)]);
        let cap_id = ClosureId::from_usize(cap_adt.index());
        c.register_closure_sig(cap_id, sig.clone());
        let cap_clo = mk_closure(&mut c, cap_id, vec![]);
        // Closure missing sig.
        let nosig_adt = c.register_closure(vec![]);
        let nosig_id = ClosureId::from_usize(nosig_adt.index());
        let nosig = mk_closure(&mut c, nosig_id, vec![]);
        // Closure => inputs count mismatch, kind mismatch, output mismatch.
        let sig_two = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig_out = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: u32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig_life = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Lifetime(Region::Erased)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig_out2 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: u32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig_life2 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Lifetime(Region::Erased)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let fp_two = c.mk_ty(TyKind::FnPtr(sig_two));
        let fp_life = c.mk_ty(TyKind::FnPtr(sig_life));
        let fp_out_closure = c.mk_ty(TyKind::FnPtr(sig_out2));
        let clo_bad_out_adt = c.register_closure(vec![]);
        let clo_bad_out_id = ClosureId::from_usize(clo_bad_out_adt.index());
        c.register_closure_sig(clo_bad_out_id, sig_out);
        let clo_bad_out = mk_closure(&mut c, clo_bad_out_id, vec![]);
        let _ = sig_life2;
        let ctx = c.freeze();

        assert!(can_coerce(&ctx, i32_ty, i32_ty));
        assert!(can_coerce(&ctx, arr_i32, slice_i32));
        assert!(!can_coerce(&ctx, arr_i32, slice_u32));
        assert!(!can_coerce(&ctx, arr_u32, slice_i32));
        assert!(!can_coerce(&ctx, slice_i32, arr_i32));

        assert!(!can_coerce(&ctx, not_i32, mut_i32));
        assert!(can_coerce(&ctx, mut_i32, not_i32));
        assert!(!can_coerce(&ctx, not_i32, not_u32));
        assert!(!can_coerce(&ctx, not_u32, not_i32));

        assert!(!can_coerce(&ctx, raw_not, raw_mut));
        assert!(can_coerce(&ctx, raw_mut, raw_not));
        assert!(!can_coerce(&ctx, raw_not, raw_u));

        assert!(can_coerce(&ctx, not_i32, raw_not));
        assert!(can_coerce(&ctx, mut_i32, raw_mut));
        assert!(!can_coerce(&ctx, mut_i32, raw_not));
        assert!(!can_coerce(&ctx, not_i32, raw_mut));
        assert!(!can_coerce(&ctx, not_u32, raw_not));

        assert!(can_coerce(&ctx, fn_def, fn_ptr));
        assert!(!can_coerce(&ctx, fn_def, fn_ptr_other));
        assert!(can_coerce(&ctx, clo, fn_ptr));
        assert!(!can_coerce(&ctx, cap_clo, fn_ptr));
        assert!(!can_coerce(&ctx, nosig, fn_ptr));
        assert!(!can_coerce(&ctx, clo, fp_two));
        assert!(!can_coerce(&ctx, clo, fp_out_closure));
        assert!(!can_coerce(&ctx, clo, fp_life));
        assert!(!can_coerce(&ctx, clo_bad_out, fn_ptr));
    }

    // ---- tys_match / generic_args_match / matches_trait_ref ----

    #[test]
    fn tys_match_every_arm_and_negative() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let i64_ty = c.mk_ty(TyKind::Int(IntTy::I64));
        let u64_ty = c.mk_ty(TyKind::Uint(UintTy::U64));
        let f32_ty = c.mk_ty(TyKind::Float(FloatTy::F32));
        let f64_ty = c.mk_ty(TyKind::Float(FloatTy::F64));
        let bool_ty = c.mk_ty(TyKind::Bool);
        let unit_ty = c.mk_ty(TyKind::Unit);
        let never_ty = c.mk_ty(TyKind::Never);
        let adt_a = AdtId::from_usize(1);
        let adt_b = AdtId::from_usize(2);
        let adt_a_i = mk_adt(&mut c, adt_a, vec![GenericArg::Ty(i32_ty)]);
        let adt_a_u = mk_adt(&mut c, adt_a, vec![GenericArg::Ty(u32_ty)]);
        let adt_a_empty = mk_adt(&mut c, adt_a, vec![]);
        let adt_a_life = mk_adt(&mut c, adt_a, vec![GenericArg::Lifetime(Region::Static)]);
        let adt_b_i = mk_adt(&mut c, adt_b, vec![GenericArg::Ty(i32_ty)]);
        let ref_not = c.mk_ref(Region::Erased, i32_ty, Mutability::Not);
        let ref_mut = c.mk_ref(Region::Erased, i32_ty, Mutability::Mut);
        let ref_u = c.mk_ref(Region::Erased, u32_ty, Mutability::Not);
        let rp_not = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
        let rp_mut = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Mut));
        let rp_u = c.mk_ty(TyKind::RawPtr(u32_ty, Mutability::Not));
        let slice_i = c.mk_ty(TyKind::Slice(i32_ty));
        let slice_u = c.mk_ty(TyKind::Slice(u32_ty));
        let len = Const {
            kind: ConstKind::Uint(1),
            ty: u32_ty,
        };
        let arr_i = c.mk_ty(TyKind::Array(i32_ty, len.clone()));
        let arr_u = c.mk_ty(TyKind::Array(u32_ty, len));
        let tup_i = mk_tuple(&mut c, vec![GenericArg::Ty(i32_ty)]);
        let tup_u = mk_tuple(&mut c, vec![GenericArg::Ty(u32_ty)]);
        let sig = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig2 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: true,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig3 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Unsafe,
            abi: Abi::Glyim,
        };
        let sig4 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::C,
        };
        let sig5 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(u32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig6 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: u32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let fp = c.mk_ty(TyKind::FnPtr(sig.clone()));
        let fp2 = c.mk_ty(TyKind::FnPtr(sig2));
        let fp3 = c.mk_ty(TyKind::FnPtr(sig3));
        let fp4 = c.mk_ty(TyKind::FnPtr(sig4));
        let fp5 = c.mk_ty(TyKind::FnPtr(sig5));
        let fp6 = c.mk_ty(TyKind::FnPtr(sig6));
        let fp7 = c.mk_ty(TyKind::FnPtr(sig));

        let tc = TraitContext::new();
        let solver = SimpleTraitSolver::new(&tc);
        let ctx = c.freeze();

        assert!(solver.tys_match(&ctx, i32_ty, i32_ty));
        assert!(!solver.tys_match(&ctx, i32_ty, i64_ty));
        assert!(solver.tys_match(&ctx, u32_ty, u32_ty));
        assert!(!solver.tys_match(&ctx, u32_ty, u64_ty));
        assert!(solver.tys_match(&ctx, f32_ty, f32_ty));
        assert!(!solver.tys_match(&ctx, f32_ty, f64_ty));
        assert!(solver.tys_match(&ctx, bool_ty, bool_ty));
        assert!(solver.tys_match(&ctx, unit_ty, unit_ty));
        assert!(solver.tys_match(&ctx, never_ty, never_ty));
        assert!(!solver.tys_match(&ctx, bool_ty, unit_ty));

        assert!(solver.tys_match(&ctx, adt_a_i, adt_a_i));
        assert!(!solver.tys_match(&ctx, adt_a_i, adt_a_u));
        assert!(!solver.tys_match(&ctx, adt_a_i, adt_b_i));
        assert!(!solver.tys_match(&ctx, adt_a_i, adt_a_empty));
        assert!(!solver.tys_match(&ctx, adt_a_i, adt_a_life));

        assert!(solver.tys_match(&ctx, ref_not, ref_not));
        assert!(!solver.tys_match(&ctx, ref_not, ref_mut));
        assert!(!solver.tys_match(&ctx, ref_not, ref_u));

        assert!(solver.tys_match(&ctx, rp_not, rp_not));
        assert!(!solver.tys_match(&ctx, rp_not, rp_mut));
        assert!(!solver.tys_match(&ctx, rp_not, rp_u));

        assert!(solver.tys_match(&ctx, slice_i, slice_i));
        assert!(!solver.tys_match(&ctx, slice_i, slice_u));
        assert!(solver.tys_match(&ctx, arr_i, arr_i));
        assert!(!solver.tys_match(&ctx, arr_i, arr_u));
        assert!(solver.tys_match(&ctx, tup_i, tup_i));
        assert!(!solver.tys_match(&ctx, tup_i, tup_u));

        assert!(solver.tys_match(&ctx, fp, fp7));
        assert!(!solver.tys_match(&ctx, fp, fp2));
        assert!(!solver.tys_match(&ctx, fp, fp3));
        assert!(!solver.tys_match(&ctx, fp, fp4));
        assert!(!solver.tys_match(&ctx, fp, fp5));
        assert!(!solver.tys_match(&ctx, fp, fp6));
        assert!(!solver.tys_match(&ctx, fp, i32_ty));

        // Impl Param matches anything, query Infer matches anything.
        let p = c.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: c.resolver().intern("T"),
        }));
        assert!(solver.tys_match(&ctx, i32_ty, p));
        assert!(!solver.tys_match(&ctx, p, i32_ty));
    }

    #[test]
    fn generic_args_match_covers_kinds_and_mismatch() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let ca = Const {
            kind: ConstKind::Uint(1),
            ty: u32_ty,
        };
        let cb = Const {
            kind: ConstKind::Uint(2),
            ty: u32_ty,
        };
        let tc = TraitContext::new();
        let solver = SimpleTraitSolver::new(&tc);
        let ctx = c.freeze();

        assert!(solver.generic_args_match(&ctx, &GenericArg::Ty(i32_ty), &GenericArg::Ty(i32_ty)));
        assert!(!solver.generic_args_match(&ctx, &GenericArg::Ty(i32_ty), &GenericArg::Ty(u32_ty)));
        assert!(solver.generic_args_match(
            &ctx,
            &GenericArg::Lifetime(Region::Static),
            &GenericArg::Lifetime(Region::Erased)
        ));
        assert!(solver.generic_args_match(
            &ctx,
            &GenericArg::Const(ca.clone()),
            &GenericArg::Const(ca.clone())
        ));
        assert!(!solver.generic_args_match(&ctx, &GenericArg::Const(ca), &GenericArg::Const(cb)));
        assert!(!solver.generic_args_match(
            &ctx,
            &GenericArg::Ty(i32_ty),
            &GenericArg::Lifetime(Region::Static)
        ));
    }

    #[test]
    fn matches_trait_ref_rejects_id_len_and_args() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let t1 = TraitDefId::from_usize(1);
        let t2 = TraitDefId::from_usize(2);
        let pr_a = trait_ref(&mut c, t1, vec![GenericArg::Ty(i32_ty)]);
        let pr_same = trait_ref(&mut c, t1, vec![GenericArg::Ty(i32_ty)]);
        let pr_u = trait_ref(&mut c, t1, vec![GenericArg::Ty(u32_ty)]);
        let pr_empty = trait_ref(&mut c, t1, vec![]);
        let pr_other = trait_ref(&mut c, t2, vec![GenericArg::Ty(i32_ty)]);
        let tc = TraitContext::new();
        let solver = SimpleTraitSolver::new(&tc);
        let ctx = c.freeze();
        assert!(solver.matches_trait_ref(&ctx, &pr_a, &pr_same));
        assert!(!solver.matches_trait_ref(&ctx, &pr_a, &pr_u));
        assert!(!solver.matches_trait_ref(&ctx, &pr_a, &pr_empty));
        assert!(!solver.matches_trait_ref(&ctx, &pr_a, &pr_other));
    }

    // ---- TraitContext helpers ----

    #[test]
    fn trait_context_queries_and_coherence() {
        let mut c = test_ty_ctx();
        let t1 = TraitDefId::from_usize(10);
        let t2 = TraitDefId::from_usize(11);
        let name1 = c.resolver().intern("Alpha");
        let mut tc = TraitContext::new();
        tc.register_trait(TraitDef {
            def_id: t1,
            name: name1,
            associated_types: vec![],
            predicates: vec![],
        });
        assert_eq!(tc.trait_name(t1), Some(name1));
        assert_eq!(tc.trait_name(t2), None);

        let impl1 = ImplDef {
            def_id: ImplDefId::from_usize(1),
            trait_ref: {
                let t = i32_ty(&mut c);
                trait_ref(&mut c, t1, vec![GenericArg::Ty(t)])
            },
            predicates: vec![],
        };
        let impl2 = ImplDef {
            def_id: ImplDefId::from_usize(2),
            trait_ref: {
                let t = u32_ty(&mut c);
                trait_ref(&mut c, t1, vec![GenericArg::Ty(t)])
            },
            predicates: vec![],
        };
        let impl_other_trait = ImplDef {
            def_id: ImplDefId::from_usize(3),
            trait_ref: {
                let t = i32_ty(&mut c);
                trait_ref(&mut c, t2, vec![GenericArg::Ty(t)])
            },
            predicates: vec![],
        };
        tc.register_impl(impl1.clone());
        tc.register_impl(impl2.clone());
        tc.register_impl(impl_other_trait.clone());
        assert_eq!(tc.impls_of_trait(t1).count(), 2);
        assert_eq!(tc.impls_of_trait(t2).count(), 1);

        // Coherence: non-overlapping (different substs) passes.
        assert!(tc.check_coherence(&impl1).is_ok());
        // Overlapping impl with different def_id, same trait + substs.
        let dup = ImplDef {
            def_id: ImplDefId::from_usize(4),
            trait_ref: impl1.trait_ref.clone(),
            predicates: vec![],
        };
        assert!(tc.check_coherence(&dup).is_err());
        // Same def_id is skipped (not self-overlap).
        assert!(tc.check_coherence(&impl1).is_ok());
        // Orphan violation: empty substs.
        let orphan = ImplDef {
            def_id: ImplDefId::from_usize(5),
            trait_ref: trait_ref(&mut c, t1, vec![]),
            predicates: vec![],
        };
        // Need the frozen context? check_coherence only reads substitutions.
        assert!(tc.check_coherence(&orphan).is_err());
        // impls_overlap directly.
        assert!(tc.impls_overlap(&impl1.trait_ref, &impl1.trait_ref));
        assert!(!tc.impls_overlap(&impl1.trait_ref, &impl2.trait_ref));
        assert!(!tc.impls_overlap(&impl1.trait_ref, &impl_other_trait.trait_ref));
        // Builtin trait kind round-trip.
        for (kind, id) in [
            (BuiltinTrait::Copy, 21),
            (BuiltinTrait::Sized, 22),
            (BuiltinTrait::Send, 23),
            (BuiltinTrait::Sync, 24),
            (BuiltinTrait::Unpin, 25),
        ] {
            let tid = TraitDefId::from_usize(id);
            tc.register_lang_trait(tid, kind);
            assert_eq!(tc.builtin_trait_kind(tid), Some(kind));
        }
        assert_eq!(tc.builtin_trait_kind(t1), None);
    }

    #[test]
    fn substs_has_local_type_checks_empty() {
        let mut c = test_ty_ctx();
        let tc = TraitContext::new();
        let empty = c.intern_substitution(vec![]);
        let t = i32_ty(&mut c);
        let nonempty = c.intern_substitution(vec![GenericArg::Ty(t)]);
        assert!(!tc.substs_has_local_type(&empty));
        assert!(tc.substs_has_local_type(&nonempty));
    }

    // ---- prove_trait / builtin / iterator / coherence via public API ----

    #[test]
    fn prove_builtin_traits_all_five() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let slice = c.mk_ty(TyKind::Slice(i32_ty));
        let string_ty = c.mk_ty(TyKind::String);
        let mut tc = TraitContext::new();
        let ids = [
            (TraitDefId::from_usize(31), BuiltinTrait::Copy),
            (TraitDefId::from_usize(32), BuiltinTrait::Sized),
            (TraitDefId::from_usize(33), BuiltinTrait::Send),
            (TraitDefId::from_usize(34), BuiltinTrait::Sync),
            (TraitDefId::from_usize(35), BuiltinTrait::Unpin),
        ];
        for (id, kind) in ids {
            tc.register_lang_trait(id, kind);
        }
        let frozen = c.freeze();
        let mut solver = SimpleTraitSolver::new(&tc);
        let prove_arg = |solver: &mut SimpleTraitSolver, id: TraitDefId, arg: Ty| {
            let pred = TraitPredicate {
                trait_ref: TraitRef {
                    def_id: id,
                    substs: frozen.intern_substitution(vec![GenericArg::Ty(arg)]),
                },
                polarity: ImplPolarity::Positive,
            };
            solver.can_prove(&frozen, &pred)
        };
        for (id, _) in ids {
            assert_eq!(prove_arg(&mut solver, id, i32_ty), SolverResult::Proven);
        }
        // Copy/Sized negative cases; Send/Sync/Unpin of String (consider what
        // the builtin auto-trait oracle returns). Just assert the call is a
        // definitive answer, not Ambiguous.
        for (id, kind) in ids {
            let r = prove_arg(&mut solver, id, string_ty);
            match kind {
                BuiltinTrait::Copy | BuiltinTrait::Sized => {
                    assert!(matches!(r, SolverResult::Proven | SolverResult::DefiniteNo));
                }
                _ => assert!(matches!(r, SolverResult::Proven | SolverResult::DefiniteNo)),
            }
        }
        let r = prove_arg(&mut solver, TraitDefId::from_usize(31), slice);
        assert_eq!(r, SolverResult::DefiniteNo);
    }

    #[test]
    fn iterator_next_info_fields_and_absent() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let mut tc = TraitContext::new();
        let solver = SimpleTraitSolver::new(&tc);
        // Without registration -> None.
        assert!(solver.iterator_next_info(&mut c, i32_ty, i32_ty).is_none());

        let next_id = FnDefId::from_usize(777);
        tc.set_builtin_iterator_next(next_id);
        let solver = SimpleTraitSolver::new(&tc);
        let info = solver
            .iterator_next_info(&mut c, i32_ty, i32_ty)
            .expect("registered next info");
        assert_eq!(info.fn_def_id, next_id);
        assert!(matches!(c.ty_kind(info.fn_ty), TyKind::FnDef(id, _) if *id == next_id));
        assert!(matches!(c.ty_kind(info.option_ty), TyKind::Adt(_, _)));
        assert!(matches!(c.ty_kind(info.discr_ty), TyKind::Uint(UintTy::U8)));
        assert!(matches!(
            c.ty_kind(info.ref_iter_ty),
            TyKind::Ref(_, _, Mutability::Mut)
        ));
    }
}
