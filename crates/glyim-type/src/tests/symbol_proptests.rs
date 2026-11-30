//! Property tests for the `Symbol`/`Instance` mangler seam (plan §6 M5.3).
//!
//! Plan acceptance line (M5.3): *"`MonoTy`, `Instance`, `Symbol`: single
//! mangler (injective + round-trip proptest); backends consume
//! `Vec<CodegenItem>`"* with the `DoD` *"`String` symbols absent from
//! mid/back-end APIs"*. This module pins the mangler contract the
//! monomorphizer and every backend symbol table lean on:
//!
//! * **one mangler** — every `Symbol` spelling is minted through a single
//!   formatting function behind the typed constructors; no call site
//!   formats its own symbol string (the `(String, Arc<Body>)` seam this
//!   replaces had four minting sites: `mangle_fn_symbol`, the closure
//!   fallback in `prepare_compilation`, the empty-CGU fallback in
//!   `EmitPhase`, and a `format!("{item:?}")` Debug fallback for
//!   non-function mono items);
//! * **injective** — distinct `(def_id, substitution)` pairs (and distinct
//!   mangler families) never produce the same spelling, so two
//!   instantiations cannot collide in an object file;
//! * **round-trip** — `Symbol::parse` inverts every glyim-mangled spelling
//!   back to the identity that minted it (the property the linker-visible
//!   symbol table needs to be debuggable and the bytecode string pool
//!   verifiable).
//!
//! Spelling compatibility: the function-family spellings are byte-identical
//! to the legacy `mangle_fn_symbol` form (`__glyim_fn_<id>` /
//! `__glyim_fn_<id>_<idx>_<len>`), so link-time symbol tables and the
//! bytecode wire format keep their shape across the seam swap.
//!
//! Types are drawn from the same fixed palette of param-free primitives the
//! substitution proptests use, so the properties reason about handles
//! rather than the inference machinery. Runs in the default `cargo test` PR
//! tier.

use proptest::prelude::*;

use crate::mono::{Instance, ParsedSymbol, Symbol};
use crate::substitution::{GenericArg, Substitution};
use crate::tests::substitution_proptests::{palette_strategy, palette_ty};
use crate::{Ty, TyCtxMut};
use glyim_core::def_id::{ClosureId, ConstDefId, FnDefId, StaticDefId};
use glyim_core::interner::Interner;

/// Crate-local `TyCtxMut` mint (the glyim-test helper returns the
/// extern-crate instantiation, which is a distinct type world here).
fn test_ctx() -> TyCtxMut {
    TyCtxMut::new(Interner::new())
}

// ---------------------------------------------------------------------
// One mangler: every family routes through the same formatter, and the
// function family keeps the legacy byte-identical spelling.
// ---------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The function family keeps the legacy `mangle_fn_symbol` spelling
    /// byte-for-byte (empty substitution → `__glyim_fn_<id>`, otherwise
    /// `__glyim_fn_<id>_<idx>_<len>`): the seam swap must not churn link
    /// symbols or bytecode wire strings.
    #[test]
    fn fn_family_keeps_legacy_spelling(
        def_id in any::<u32>(),
        idx in any::<u32>(),
        len in any::<u16>(),
    ) {
        let sub = Substitution::from_parts(idx, len);
        let instance = Instance::new(FnDefId::from_usize(def_id as usize), sub);
        let symbol = instance.symbol();
        let expected = if sub.is_empty() {
            format!("__glyim_fn_{def_id}")
        } else {
            format!("__glyim_fn_{def_id}_{}_{}", sub.index(), sub.len())
        };
        prop_assert_eq!(symbol.as_str(), expected);
    }

    /// Every mangler-minted spelling is LLVM-safe: only `[A-Za-z0-9_]`,
    /// regardless of family.
    #[test]
    fn all_families_are_llvm_safe(
        def_id in any::<u32>(),
        idx in any::<u32>(),
        len in any::<u16>(),
        closure in any::<u32>(),
        static_id in any::<u32>(),
        const_id in any::<u32>(),
        ty_handle in any::<u32>(),
    ) {
        let sub = Substitution::from_parts(idx, len);
        let symbols = [
            Instance::new(FnDefId::from_usize(def_id as usize), sub).symbol(),
            Symbol::closure(ClosureId::from_usize(closure as usize)),
            Symbol::static_item(StaticDefId::from_usize(static_id as usize)),
            Symbol::const_item(
                ConstDefId::from_usize(const_id as usize),
                sub,
            ),
            Symbol::drop_glue(Ty::from_usize(ty_handle as usize)),
        ];
        for symbol in symbols {
            prop_assert!(
                symbol.as_str().chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "LLVM-safe charset: {}", symbol.as_str()
            );
        }
    }

    // -----------------------------------------------------------------
    // Injectivity: distinct identities never share a spelling — within
    // the function family (the collision the nested-unwrap bug class
    // produced) and across families.
    // -----------------------------------------------------------------

    /// Distinct `(def_id, substitution)` pairs mangle to distinct symbols
    /// and the same pair repeats the same symbol (determinism).
    #[test]
    fn fn_family_is_deterministic_and_injective(
        def_a in any::<u32>(),
        def_b in any::<u32>(),
        idx_a in any::<u32>(),
        idx_b in any::<u32>(),
        len_a in any::<u16>(),
        len_b in any::<u16>(),
    ) {
        let sub_a = Substitution::from_parts(idx_a, len_a);
        let sub_b = Substitution::from_parts(idx_b, len_b);
        let sym_a = Instance::new(FnDefId::from_usize(def_a as usize), sub_a).symbol();
        let sym_b = Instance::new(FnDefId::from_usize(def_b as usize), sub_b).symbol();
        prop_assert_eq!(&sym_a, &Instance::new(FnDefId::from_usize(def_a as usize), sub_a).symbol());
        prop_assert_eq!(
            sym_a == sym_b,
            def_a == def_b && sub_a == sub_b,
            "distinct pairs, distinct symbols"
        );
    }

    /// Distinct mangler families never produce the same spelling: a
    /// function instantiation, a closure body, a static, a const and a
    /// drop-glue body are five disjoint symbol namespaces even when the
    /// raw ids coincide.
    #[test]
    fn families_are_disjoint(
        def_id in any::<u32>(),
        idx in any::<u32>(),
        len in any::<u16>(),
    ) {
        let sub = Substitution::from_parts(idx, len);
        let fn_sym = Instance::new(FnDefId::from_usize(def_id as usize), sub).symbol();
        let closure_sym = Symbol::closure(ClosureId::from_usize(def_id as usize));
        let static_sym = Symbol::static_item(StaticDefId::from_usize(def_id as usize));
        let const_sym = Symbol::const_item(ConstDefId::from_usize(def_id as usize), sub);
        let glue_sym = Symbol::drop_glue(Ty::from_usize(def_id as usize));
        let all = [fn_sym.as_str(), closure_sym.as_str(), static_sym.as_str(), const_sym.as_str(), glue_sym.as_str()];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                prop_assert!(a != b, "families must be disjoint: {a} vs {b}");
            }
        }
    }

    // -----------------------------------------------------------------
    // Round-trip: `Symbol::parse` inverts every glyim-mangled spelling.
    // -----------------------------------------------------------------

    /// Function-family symbols parse back to the exact `(def_id,
    /// (subst index, len))` identity that minted them.
    #[test]
    fn fn_symbols_round_trip(
        def_id in any::<u32>(),
        idx in any::<u32>(),
        len in any::<u16>(),
    ) {
        let sub = Substitution::from_parts(idx, len);
        let symbol = Instance::new(FnDefId::from_usize(def_id as usize), sub).symbol();
        match Symbol::parse(symbol.as_str()) {
            Some(ParsedSymbol::Fn { def_id: parsed_def, subst_index, subst_len }) => {
                prop_assert_eq!(parsed_def, def_id);
                prop_assert_eq!(subst_index, sub.index());
                prop_assert_eq!(subst_len, u32::from(sub.len()));
            }
            other => prop_assert!(false, "fn symbol did not round-trip: {other:?}"),
        }
    }

    /// Non-function glyim families parse back to their own family tag
    /// with the identity that minted them.
    #[test]
    fn non_fn_symbols_round_trip(
        closure in any::<u32>(),
        static_id in any::<u32>(),
        const_id in any::<u32>(),
        idx in any::<u32>(),
        len in any::<u16>(),
        ty_handle in any::<u32>(),
    ) {
        let sub = Substitution::from_parts(idx, len);
        let closure_sym = Symbol::closure(ClosureId::from_usize(closure as usize));
        prop_assert_eq!(
            Symbol::parse(closure_sym.as_str()),
            Some(ParsedSymbol::Closure { closure_id: closure })
        );
        let static_sym = Symbol::static_item(StaticDefId::from_usize(static_id as usize));
        prop_assert_eq!(
            Symbol::parse(static_sym.as_str()),
            Some(ParsedSymbol::Static { def_id: static_id })
        );
        let const_sym = Symbol::const_item(ConstDefId::from_usize(const_id as usize), sub);
        match Symbol::parse(const_sym.as_str()) {
            Some(ParsedSymbol::Const { def_id: parsed_def, subst_index, subst_len }) => {
                prop_assert_eq!(parsed_def, const_id);
                prop_assert_eq!(subst_index, sub.index());
                prop_assert_eq!(subst_len, u32::from(sub.len()));
            }
            other => prop_assert!(false, "const symbol did not round-trip: {other:?}"),
        }
        let glue_sym = Symbol::drop_glue(Ty::from_usize(ty_handle as usize));
        prop_assert_eq!(
            Symbol::parse(glue_sym.as_str()),
            Some(ParsedSymbol::DropGlue { ty_raw: ty_handle })
        );
    }

    /// An extern (user-specified ABI) name parses as `Extern` — the
    /// mangler never rewrites it — unless it collides with a glyim
    /// spelling shape, in which case the glyim interpretation wins (the
    /// pre-existing linker reality; documented on [`Symbol::extern_fn`]).
    #[test]
    fn extern_names_parse_as_extern(name in "[a-z][a-z0-9_]{2,20}") {
        let symbol = Symbol::extern_fn(&name);
        prop_assert_eq!(symbol.as_str(), name.as_str());
        prop_assert_eq!(Symbol::parse(&name), Some(ParsedSymbol::Extern));
    }

    /// Substitutions interned from real type palettes mangle to the same
    /// spelling as their `(index, len)` key, and distinct palettes keep
    /// distinct symbols (the monomorphizer's collision contract, now
    /// through the `Instance` seam).
    #[test]
    fn interned_substitutions_mangle_injectively(
        kinds_a in proptest::collection::vec(palette_strategy(), 0..4),
        kinds_b in proptest::collection::vec(palette_strategy(), 0..4),
        def_a in any::<u32>(),
        def_b in any::<u32>(),
    ) {
        let mut ctx = test_ctx();
        let to_sub = |ctx: &mut TyCtxMut, kinds: &[crate::tests::substitution_proptests::PaletteTy]| {
            let args = kinds
                .iter()
                .map(|k| GenericArg::Ty(palette_ty(ctx, *k)))
                .collect();
            ctx.intern_substitution(args)
        };
        let sub_a = to_sub(&mut ctx, &kinds_a);
        let sub_b = to_sub(&mut ctx, &kinds_b);
        let sym_a = Instance::new(FnDefId::from_usize(def_a as usize), sub_a).symbol();
        let sym_b = Instance::new(FnDefId::from_usize(def_b as usize), sub_b).symbol();
        prop_assert_eq!(
            sym_a.as_str() == sym_b.as_str(),
            def_a == def_b && sub_a == sub_b,
            "distinct (def, substs) pairs, distinct symbols"
        );
    }
}
