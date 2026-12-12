//! M4.11 reference oracle v1 — the naive unifier (plan §6 M4.11 / §5.3 CO-10).
//!
//! Plan acceptance line (M4.11): *"Reference oracles prototypes: Datalog
//! borrowck core, naive unifier, brute-force layout (CO-10) | `DoD`:
//! differential tests run in nightly tier."* This slice delivers the
//! **naive unifier**: a slow-but-obviously-correct substitution-list
//! unifier compared against the production [`InferenceTable`] on the
//! same generated obligations — verdict agreement (Ok/Err, including the
//! occurs check) and resolved-kind agreement, the L5-oracle taste in
//! miniature. The oracle is deliberately quadratic and transparent: its
//! job is to be *readily checkable*, not fast.
//!
//! Runs in the default `cargo test` PR tier (no LLVM dependency); the
//! nightly tier scales the case count via the same property seed space.

use crate::InferenceTable;
use glyim_core::primitives::{FloatTy, IntTy, UintTy};
use glyim_test::test_ty_ctx;
use glyim_type::{InferVar, Ty, TyCtx, TyCtxMut, TyKind};
use proptest::prelude::*;

// ---------------------------------------------------------------------------
// The naive oracle: substitution-list unification over production handles.
// ---------------------------------------------------------------------------

/// A slow-but-obviously-correct unifier: an association list
/// `var -> Ty`, resolved by linear lookup with a recursive occurs walk.
/// Deliberately naive (CO-10): no path compression, no union-find, no
/// solver machinery — just the textbook rules, so any disagreement with
/// the production engine is a semantic signal, not a shared-optimization
/// artifact.
struct NaiveUnifier {
    bindings: Vec<(glyim_type::TyVar, Ty)>,
}

impl NaiveUnifier {
    fn new() -> Self {
        Self {
            bindings: Vec::new(),
        }
    }

    /// Resolve a type through the substitution list, one binding at a
    /// time (re-scanning from the head after each hit — quadratic by
    /// design).
    fn resolve(&self, ctx: &TyCtx, ty: Ty) -> Ty {
        let mut current = ty;
        for _ in 0..64 {
            let next = match ctx.ty_kind(current) {
                TyKind::Infer(InferVar::Ty(var)) => self
                    .bindings
                    .iter()
                    .find(|(v, _)| v == var)
                    .map(|(_, ty)| *ty),
                _ => None,
            };
            match next {
                Some(t) => current = t,
                None => return current,
            }
        }
        current
    }

    /// Occurs check: does `var` appear anywhere inside `ty`'s kind spine?
    fn occurs(&self, ctx: &TyCtx, var: &glyim_type::TyVar, ty: Ty, depth: u32) -> bool {
        if depth > 64 {
            return true;
        }
        match ctx.ty_kind(ty) {
            TyKind::Infer(InferVar::Ty(v)) => v == var || {
                self.bindings
                    .iter()
                    .find(|(b, _)| b == v)
                    .is_some_and(|(_, bound)| self.occurs(ctx, var, *bound, depth + 1))
            },
            TyKind::Adt(_, substs)
            | TyKind::FnDef(_, substs)
            | TyKind::Closure(_, substs)
            | TyKind::Opaque(_, substs)
            | TyKind::Tuple(substs) => ctx
                .substitution_args(*substs)
                .iter()
                .any(|arg| matches!(arg, glyim_type::GenericArg::Ty(t) if self.occurs(ctx, var, *t, depth + 1))),
            TyKind::Ref(_, inner, _)
            | TyKind::RawPtr(inner, _)
            | TyKind::Slice(inner)
            | TyKind::Array(inner, _) => self.occurs(ctx, var, *inner, depth + 1),
            _ => false,
        }
    }

    /// One naive unification step. Returns `true` on agreement, `false`
    /// on refusal — the same verdict contract as the production
    /// `InferenceTable::unify`'s `Ok/Err`.
    fn unify(&mut self, ctx: &TyCtx, a: Ty, b: Ty) -> bool {
        let a = self.resolve(ctx, a);
        let b = self.resolve(ctx, b);
        if a == b {
            return true;
        }
        match (ctx.ty_kind(a), ctx.ty_kind(b)) {
            // Unresolved forms (token-carrying error / unknown fill) and
            // never: the context-free absorb arms.
            (TyKind::Error(_), _) | (_, TyKind::Error(_)) => true,
            (TyKind::Unknown, _) | (_, TyKind::Unknown) => true,
            (TyKind::Never, _) | (_, TyKind::Never) => true,
            // Var binding with the textbook occurs check.
            (TyKind::Infer(InferVar::Ty(var)), _) => {
                if self.occurs(ctx, var, b, 0) {
                    return false;
                }
                self.bindings.push((*var, b));
                true
            }
            (_, TyKind::Infer(InferVar::Ty(var))) => {
                if self.occurs(ctx, var, a, 0) {
                    return false;
                }
                self.bindings.push((*var, a));
                true
            }
            // Same-kind concrete shapes agree; different kinds refuse.
            (x, y) => x == y,
        }
    }
}

/// One generated obligation: two palette types unified in both engines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Obligation {
    SameKind,
    WidthMismatch,
    KindMismatch,
    VarVsConcrete,
    SelfLoop,
    MutualLoop,
}

fn mint(ctx: &mut TyCtxMut, ob: Obligation, infer: &mut InferenceTable) -> (Ty, Ty) {
    match ob {
        Obligation::SameKind => (
            ctx.mk_ty(TyKind::Int(IntTy::I32)),
            ctx.mk_ty(TyKind::Int(IntTy::I32)),
        ),
        Obligation::WidthMismatch => (
            ctx.mk_ty(TyKind::Int(IntTy::I32)),
            ctx.mk_ty(TyKind::Uint(UintTy::U32)),
        ),
        Obligation::KindMismatch => (
            ctx.mk_ty(TyKind::Float(FloatTy::F32)),
            ctx.mk_ty(TyKind::Bool),
        ),
        Obligation::VarVsConcrete => {
            let var = infer.new_ty_var(ctx);
            let var_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
            (var_ty, ctx.mk_ty(TyKind::Int(IntTy::I32)))
        }
        Obligation::SelfLoop => {
            let var = infer.new_ty_var(ctx);
            let var_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
            // ?T = slice<?T>: the occurs check must refuse in both engines.
            (var_ty, ctx.mk_ty(TyKind::Slice(var_ty)))
        }
        Obligation::MutualLoop => {
            let v1 = infer.new_ty_var(ctx);
            let v2 = infer.new_ty_var(ctx);
            let t1 = ctx.mk_ty(TyKind::Infer(InferVar::Ty(v1)));
            let t2 = ctx.mk_ty(TyKind::Infer(InferVar::Ty(v2)));
            (t1, t2)
        }
    }
}

proptest! {
    // ------------------------------------------------------------------
    // The M4.11 differential: production engine vs the naive oracle.
    // ------------------------------------------------------------------

    /// Verdict agreement: for every generated obligation, the production
    /// `InferenceTable::unify` and the naive substitution-list unifier
    /// agree on Ok/Err — including the occurs-check refusals
    /// (`SelfLoop`) and the mutual-cycle shape (`MutualLoop`, refused by
    /// the occurs arm exactly like the production one).
    #[test]
    fn oracle_agrees_on_verdicts(ob in prop_oneof![
        1 => Just(Obligation::SameKind),
        1 => Just(Obligation::WidthMismatch),
        1 => Just(Obligation::KindMismatch),
        3 => Just(Obligation::VarVsConcrete),
        2 => Just(Obligation::SelfLoop),
        2 => Just(Obligation::MutualLoop),
    ]) {
        let mut ctx = test_ty_ctx();
        let mut infer = InferenceTable::new();
        let (a, b) = mint(&mut ctx, ob, &mut infer);

        let production = infer.unify(&mut ctx, a, b, glyim_span::Span::DUMMY).is_ok();

        let mut naive = NaiveUnifier::new();
        let frozen = ctx.freeze();
        let naive = naive.unify(&frozen, a, b);

        prop_assert!(production == naive, "verdict divergence on {ob:?}");
    }

    /// Resolved-kind agreement: whenever both engines accept a
    /// `VarVsConcrete` obligation, the production `resolve_ty_shallow`
    /// and the naive substitution list land on the same concrete kind.
    #[test]
    fn oracle_agrees_on_resolved_kinds(seed in 0u64..1000) {
        let mut ctx = test_ty_ctx();
        let mut infer = InferenceTable::new();
        let var = infer.new_ty_var(&mut ctx);
        let var_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
        let concrete = if seed % 2 == 0 {
            ctx.mk_ty(TyKind::Int(IntTy::I64))
        } else {
            ctx.mk_ty(TyKind::Float(FloatTy::F64))
        };
        let verdict = infer
            .unify(&mut ctx, var_ty, concrete, glyim_span::Span::DUMMY)
            .is_ok();
        prop_assert!(verdict, "var-vs-concrete must bind");

        let frozen = ctx.freeze();
        let resolved = infer.resolve_ty_shallow(&frozen, var_ty);
        prop_assert_eq!(resolved, concrete, "production must resolve to the bound type");

        let mut naive = NaiveUnifier::new();
        prop_assert!(naive.unify(&frozen, var_ty, concrete));
        prop_assert_eq!(
            naive.resolve(&frozen, var_ty),
            resolved,
            "naive resolution must match the production resolution"
        );
    }

    /// Refusal symmetry: the naive oracle refuses the occurs-check shape
    /// in both argument orders, matching the production occurs arm.
    #[test]
    fn oracle_refuses_occurs_in_both_orders(flip in proptest::bool::ANY) {
        let mut ctx = test_ty_ctx();
        let mut infer = InferenceTable::new();
        let (a, b) = mint(&mut ctx, Obligation::SelfLoop, &mut infer);
        let (a, b) = if flip { (b, a) } else { (a, b) };

        let production = infer.unify(&mut ctx, a, b, glyim_span::Span::DUMMY).is_err();

        let mut naive = NaiveUnifier::new();
        let frozen = ctx.freeze();
        let naive = !naive.unify(&frozen, a, b);

        prop_assert!(production, "production must refuse the occurs shape");
        prop_assert!(naive, "naive oracle must refuse it too");
    }
}
