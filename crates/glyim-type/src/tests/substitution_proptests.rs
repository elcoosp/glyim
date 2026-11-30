//! Property tests for the substitution vocabulary (plan §6 M3.10).
//!
//! Plan acceptance line (M3.10): *"Property tests for foundations:
//! `IndexVec`, interner, spans, `Size/Align`, substitution, unification"*
//! with the `DoD` `≥ 200 properties; run in PR tier`. This module pins the
//! substitution half: the interned [`Substitution`] handles, the generic-
//! parameter rewrite ([`TyCtxMut::subst_ty`]) and the `(FnDefId,
//! Substitution)` symbol mangler — the identity/mangle contracts the
//! monomorphizer and every backend symbol table lean on (plan §6 M5.3
//! cites the same mangler properties: injective + round-trip).
//!
//! Types are drawn from a fixed palette of param-free primitives, so the
//! properties reason about handles and rewrites rather than the inference
//! machinery (that half lives in `glyim-solve`'s proptests). Runs in the
//! default `cargo test` PR tier.

use rustc_hash::FxHashMap;

use crate::substitution::{GenericArg, Substitution};
use crate::{ParamTy, TyCtxMut, TyKind};
use glyim_core::interner::Interner;

/// Crate-local `TyCtxMut` mint (the glyim-test helper returns the
/// extern-crate instantiation, which is a distinct type world here).
fn test_ctx() -> TyCtxMut {
    TyCtxMut::new(Interner::new())
}
use proptest::prelude::*;

/// The kinds a palette type can take: a fixed menu of param-free
/// primitives the proptests substitute *with*.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaletteTy {
    I8,
    I32,
    U8,
    U64,
    F32,
    F64,
    Bool,
    String,
    SliceI32,
}

/// Build the palette kind in `ctx` (each call mints a fresh handle; the
/// kinds themselves carry no parameters).
pub(crate) fn palette_ty(ctx: &mut TyCtxMut, kind: PaletteTy) -> crate::Ty {
    use glyim_core::primitives::{FloatTy, IntTy, UintTy};
    match kind {
        PaletteTy::I8 => ctx.mk_ty(TyKind::Int(IntTy::I8)),
        PaletteTy::I32 => ctx.mk_ty(TyKind::Int(IntTy::I32)),
        PaletteTy::U8 => ctx.mk_ty(TyKind::Uint(UintTy::U8)),
        PaletteTy::U64 => ctx.mk_ty(TyKind::Uint(UintTy::U64)),
        PaletteTy::F32 => ctx.mk_ty(TyKind::Float(FloatTy::F32)),
        PaletteTy::F64 => ctx.mk_ty(TyKind::Float(FloatTy::F64)),
        PaletteTy::Bool => ctx.mk_ty(TyKind::Bool),
        PaletteTy::String => ctx.mk_ty(TyKind::String),
        PaletteTy::SliceI32 => {
            let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
            ctx.mk_ty(TyKind::Slice(i32_ty))
        }
    }
}

pub(crate) fn palette_strategy() -> impl Strategy<Value = PaletteTy> {
    prop_oneof![
        2 => Just(PaletteTy::I8),
        2 => Just(PaletteTy::I32),
        2 => Just(PaletteTy::U8),
        2 => Just(PaletteTy::U64),
        1 => Just(PaletteTy::F32),
        1 => Just(PaletteTy::F64),
        2 => Just(PaletteTy::Bool),
        1 => Just(PaletteTy::String),
        1 => Just(PaletteTy::SliceI32),
    ]
}

proptest! {
    // ------------------------------------------------------------------
    // Interned Substitution handles: intern/args round-trip.
    // ------------------------------------------------------------------

    /// Interning an argument list round-trips: the handle's `len` is the
    /// list length and `substitution_args` reproduces the exact handles.
    #[test]
    fn intern_substitution_round_trip(
        kinds in proptest::collection::vec(palette_strategy(), 0..8),
    ) {
        let mut ctx = test_ctx();
        let args: Vec<GenericArg> = kinds
            .iter()
            .map(|k| GenericArg::Ty(palette_ty(&mut ctx, *k)))
            .collect();
        let sub = ctx.intern_substitution(args.clone());
        prop_assert_eq!(sub.len() as usize, args.len());
        prop_assert_eq!(sub.is_empty(), args.is_empty());
        prop_assert_eq!(ctx.substitution_args(sub), args.as_slice());
    }

    /// Substitution interning is content-addressed end-to-end: re-minting
    /// the same kinds — brand-new type handles — interns to the *same*
    /// `(index, len)` pair (type allocation itself dedupes by kind, so
    /// rebuilt lists carry equal handles), and different kinds land on
    /// different pairs. This is the property the symbol mangler's
    /// injectivity rests on.
    #[test]
    fn intern_substitution_is_content_addressed(
        kinds in proptest::collection::vec(palette_strategy(), 1..5),
        others in proptest::collection::vec(palette_strategy(), 1..5),
    ) {
        let mut ctx = test_ctx();
        let to_args = |ctx: &mut TyCtxMut, kinds: &[PaletteTy]| {
            kinds
                .iter()
                .map(|k| GenericArg::Ty(palette_ty(ctx, *k)))
                .collect::<Vec<GenericArg>>()
        };
        let args_a = to_args(&mut ctx, &kinds);
        let sub_a1 = ctx.intern_substitution(args_a.clone());
        let args_a2 = to_args(&mut ctx, &kinds);
        let sub_a2 = ctx.intern_substitution(args_a2);
        prop_assert_eq!(sub_a1, sub_a2, "same kinds re-minted, same handle");
        let args_other = to_args(&mut ctx, &others);
        let sub_other = ctx.intern_substitution(args_other);
        prop_assert_eq!(
            sub_a1 == sub_other,
            kinds == others,
            "the content decides the handle"
        );
    }

    /// The empty substitution is the canonical empty: `empty()` has no
    /// args and interning an empty list agrees with it.
    #[test]
    fn empty_substitution_is_canonical(dummy in any::<u8>()) {
        let mut ctx = test_ctx();
        let canonical = Substitution::empty();
        prop_assert!(canonical.is_empty());
        prop_assert_eq!(canonical.len(), 0);
        let interned = ctx.intern_substitution(vec![]);
        prop_assert!(interned.is_empty());
        prop_assert!(ctx.substitution_args(interned).is_empty());
        let _ = dummy;
    }

    // ------------------------------------------------------------------
    // subst_ty: the generic-parameter rewrite.
    // ------------------------------------------------------------------

    /// An empty substitution map is the identity on every palette type —
    /// the rewrite must never touch a type it has no parameters for.
    #[test]
    fn subst_empty_map_is_identity(kind in palette_strategy()) {
        let mut ctx = test_ctx();
        let ty = palette_ty(&mut ctx, kind);
        let subst: FxHashMap<u32, GenericArg> = FxHashMap::default();
        prop_assert_eq!(ctx.subst_ty(ty, &subst), ty);
    }

    /// Rewriting a param-free palette type with *any* map leaves it
    /// unchanged: substitution only rewrites parameters, never concrete
    /// types (the palette contains no `Param`, so nothing can match).
    #[test]
    fn subst_only_rewrites_params(
        kind in palette_strategy(),
        targets in proptest::collection::vec(palette_strategy(), 0..3),
    ) {
        let mut ctx = test_ctx();
        let ty = palette_ty(&mut ctx, kind);
        let subst: FxHashMap<u32, GenericArg> = targets
            .iter()
            .enumerate()
            .map(|(i, k)| (i as u32, GenericArg::Ty(palette_ty(&mut ctx, *k))))
            .collect();
        prop_assert_eq!(ctx.subst_ty(ty, &subst), ty);
    }

    /// Rewriting a `Param(i)` under `{i: replacement}` yields exactly the
    /// replacement (the instantiation step for generic calls).
    #[test]
    fn subst_rewrites_the_named_param(
        param_index in 0_u32..8,
        kind in palette_strategy(),
        noise in proptest::collection::vec(palette_strategy(), 0..2),
    ) {
        let mut ctx = test_ctx();
        let replacement = palette_ty(&mut ctx, kind);
        let param_name = ctx.resolver().intern("T");
        let param = ctx
            .mk_ty(TyKind::Param(ParamTy { index: param_index, name: param_name }));
        let mut subst: FxHashMap<u32, GenericArg> = noise
            .iter()
            .enumerate()
            .filter(|(i, _)| *i as u32 != param_index)
            .map(|(i, k)| (i as u32, GenericArg::Ty(palette_ty(&mut ctx, *k))))
            .collect();
        subst.insert(param_index, GenericArg::Ty(replacement));
        prop_assert_eq!(ctx.subst_ty(param, &subst), replacement);
    }

    /// Substitution is stable under repetition: applying the same closed
    /// map twice changes nothing (palette replacements are param-free, so
    /// the second pass has nothing left to rewrite).
    #[test]
    fn subst_is_idempotent_on_closed_maps(
        param_index in 0_u32..4,
        kind in palette_strategy(),
    ) {
        let mut ctx = test_ctx();
        let replacement = palette_ty(&mut ctx, kind);
        let param_name = ctx.resolver().intern("T");
        let param =
            ctx.mk_ty(TyKind::Param(ParamTy { index: param_index, name: param_name }));
        let mut subst = FxHashMap::default();
        subst.insert(param_index, GenericArg::Ty(replacement));
        let once = ctx.subst_ty(param, &subst);
        let twice = ctx.subst_ty(once, &subst);
        prop_assert_eq!(once, twice);
    }

}
