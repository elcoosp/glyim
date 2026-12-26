//! Higher-Ranked Trait Bounds (HRTB) implementation.
//!
//! Handles `for<'a>` bounds by:
//! 1. Creating placeholder regions in a new universe
//! 2. Substituting bound regions with placeholders in the binder's value
//! 3. Checking that the resulting predicate holds for *all* regions

use glyim_type::*;

/// Result of instantiating a binder with placeholder regions.
#[derive(Debug)]
pub struct PlaceholderInstantiation<T> {
    /// The value with bound regions replaced by placeholders.
    pub value: T,
    /// The placeholder regions that were created.
    pub placeholders: Vec<PlaceholderRegion>,
    /// The universe the placeholders live in.
    pub universe: UniverseIndex,
}

/// Instantiate a `Binder<T>` by replacing each bound region with a placeholder
/// in a new universe.
pub fn instantiate_binder_with_placeholders<T>(
    binder: &Binder<T>,
    infer: &mut crate::InferenceTable,
    ctx: &mut TyCtxMut,
) -> PlaceholderInstantiation<T>
where
    T: Clone + SubstituteBoundVars,
{
    let universe = infer.create_universe();

    let placeholders: Vec<PlaceholderRegion> = binder
        .bound_vars
        .iter()
        .enumerate()
        .filter_map(|(idx, var)| match var {
            BoundVariableKind::Region(kind) => Some(PlaceholderRegion {
                universe,
                bound: kind.clone(),
                index: idx as u32,
            }),
            _ => None,
        })
        .collect();

    let region_map = build_region_substitution(&binder.bound_vars, &placeholders);
    let value = binder.value.clone().substitute(&region_map, ctx);

    PlaceholderInstantiation {
        value,
        placeholders,
        universe,
    }
}

fn build_region_substitution(
    bound_vars: &[BoundVariableKind],
    placeholders: &[PlaceholderRegion],
) -> BoundVarSubstitution {
    // T095-PATCHED [SOLVE-30]: index `region_map` by the *original*
    // bound-var index, not by a separate running placeholder ordinal.
    // With a mixed binder like `[Ty, Region]`, `LateBound(_, 1, _)` looked
    // up `region_map[1]`, but the old code pushed placeholders into a
    // fresh vector, so position 1 held nothing — the region was never
    // substituted and escaped the check. We now allocate a full-length
    // slot per bound var and fill only the region positions.
    let mut region_map: Vec<Region> = Vec::with_capacity(bound_vars.len());
    let mut placeholder_idx = 0;
    for var in bound_vars {
        match var {
            BoundVariableKind::Region(_) => {
                if placeholder_idx < placeholders.len() {
                    region_map.push(Region::Placeholder(placeholders[placeholder_idx].clone()));
                    placeholder_idx += 1;
                } else {
                    region_map.push(Region::Erased);
                }
            }
            BoundVariableKind::Ty(_) | BoundVariableKind::Const => {
                // T095: reserve the slot so later region entries keep
                // their original indices. `Erased` here is a placeholder
                // that non-region bound vars never read.
                region_map.push(Region::Erased);
            }
        }
    }

    BoundVarSubstitution {
        region_map,
        has_placeholders: !placeholders.is_empty(),
    }
}

/// A substitution mapping bound variable indices to their replacements.
#[derive(Debug, Clone)]
pub struct BoundVarSubstitution {
    /// Maps bound region index to replacement region.
    pub region_map: Vec<Region>,
    /// Whether this substitution contains any placeholders.
    pub has_placeholders: bool,
}

impl BoundVarSubstitution {
    /// Create an empty substitution.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            region_map: Vec::new(),
            has_placeholders: false,
        }
    }
}

/// Trait for types that can have their bound variables substituted.
pub trait SubstituteBoundVars: Sized {
    /// Substitute bound variables according to the given mapping.
    #[must_use]
    fn substitute(self, sub: &BoundVarSubstitution, ctx: &mut TyCtxMut) -> Self;
}

impl SubstituteBoundVars for Region {
    fn substitute(self, sub: &BoundVarSubstitution, _ctx: &mut TyCtxMut) -> Self {
        match self {
            Region::LateBound(_depth, idx, ref _kind) => {
                if let Some(replacement) = sub.region_map.get(idx as usize) {
                    replacement.clone()
                } else {
                    self
                }
            }
            _ => self,
        }
    }
}

impl SubstituteBoundVars for Ty {
    fn substitute(self, sub: &BoundVarSubstitution, ctx: &mut TyCtxMut) -> Self {
        match ctx.ty_kind(self).clone() {
            TyKind::Ref(region, inner, mutability) => {
                let region = region.substitute(sub, ctx);
                let inner = inner.substitute(sub, ctx);
                ctx.mk_ref(region, inner, mutability)
            }
            TyKind::RawPtr(inner, mutability) => {
                let inner = inner.substitute(sub, ctx);
                ctx.mk_ty(TyKind::RawPtr(inner, mutability))
            }
            TyKind::Slice(inner) => {
                let inner = inner.substitute(sub, ctx);
                ctx.mk_ty(TyKind::Slice(inner))
            }
            TyKind::Array(inner, cnst) => {
                let inner = inner.substitute(sub, ctx);
                ctx.mk_ty(TyKind::Array(inner, cnst))
            }
            TyKind::Tuple(substs) => {
                substitute_through_generic_args(sub, ctx, substs, TyKind::Tuple)
            }
            TyKind::Adt(id, substs) => {
                let new_substs = substitute_substitution(substs, sub, ctx);
                ctx.mk_ty(TyKind::Adt(id, new_substs))
            }
            TyKind::FnDef(id, substs) => {
                let new_substs = substitute_substitution(substs, sub, ctx);
                ctx.mk_ty(TyKind::FnDef(id, new_substs))
            }
            TyKind::Closure(id, substs) => {
                let new_substs = substitute_substitution(substs, sub, ctx);
                ctx.mk_ty(TyKind::Closure(id, new_substs))
            }
            TyKind::Opaque(id, substs) => {
                let new_substs = substitute_substitution(substs, sub, ctx);
                ctx.mk_ty(TyKind::Opaque(id, new_substs))
            }
            TyKind::FnPtr(sig) => {
                let new_inputs = substitute_substitution(sig.inputs, sub, ctx);
                let new_output = sig.output.substitute(sub, ctx);
                ctx.mk_ty(TyKind::FnPtr(FnSig {
                    inputs: new_inputs,
                    output: new_output,
                    c_variadic: sig.c_variadic,
                    unsafety: sig.unsafety,
                    abi: sig.abi,
                }))
            }
            TyKind::Dynamic(preds, region) => {
                let region = region.substitute(sub, ctx);
                ctx.mk_ty(TyKind::Dynamic(preds, region))
            }
            TyKind::Projection(proj) => {
                let new_substs = substitute_substitution(proj.trait_ref.substs, sub, ctx);
                ctx.mk_ty(TyKind::Projection(ProjectionTy {
                    trait_ref: TraitRef {
                        def_id: proj.trait_ref.def_id,
                        substs: new_substs,
                    },
                    item_name: proj.item_name,
                }))
            }
            TyKind::Bound(_idx, _bound) => self,
            _ => self,
        }
    }
}

/// Helper to substitute through a Tuple, avoiding double &mut borrow on ctx.
fn substitute_through_generic_args(
    sub: &BoundVarSubstitution,
    ctx: &mut TyCtxMut,
    substs: Substitution,
    kind_ctor: impl Fn(Substitution) -> TyKind,
) -> Ty {
    let new_substs = substitute_substitution(substs, sub, ctx);
    ctx.mk_ty(kind_ctor(new_substs))
}

impl SubstituteBoundVars for Predicate {
    fn substitute(self, sub: &BoundVarSubstitution, ctx: &mut TyCtxMut) -> Self {
        match self {
            Predicate::Trait(tp) => {
                let new_substs = substitute_substitution(tp.trait_ref.substs, sub, ctx);
                Predicate::Trait(TraitPredicate {
                    trait_ref: TraitRef {
                        def_id: tp.trait_ref.def_id,
                        substs: new_substs,
                    },
                    polarity: tp.polarity,
                })
            }
            Predicate::RegionOutlives(rp) => {
                let a = rp.a.substitute(sub, ctx);
                let b = rp.b.substitute(sub, ctx);
                Predicate::RegionOutlives(RegionOutlivesPredicate { a, b })
            }
            Predicate::TypeOutlives(tp) => {
                let ty = tp.ty.substitute(sub, ctx);
                let region = tp.region.substitute(sub, ctx);
                Predicate::TypeOutlives(TypeOutlivesPredicate { ty, region })
            }
            Predicate::WellFormed(ty) => {
                let ty = ty.substitute(sub, ctx);
                Predicate::WellFormed(ty)
            }
            Predicate::Coerce(a, b) => {
                let a = a.substitute(sub, ctx);
                let b = b.substitute(sub, ctx);
                Predicate::Coerce(a, b)
            }
        }
    }
}

fn substitute_substitution(
    substs: Substitution,
    sub: &BoundVarSubstitution,
    ctx: &mut TyCtxMut,
) -> Substitution {
    let args = ctx.substitution_args(substs).to_vec();
    let new_args: Vec<GenericArg> = args
        .into_iter()
        .map(|arg| match arg {
            GenericArg::Ty(t) => GenericArg::Ty(t.substitute(sub, ctx)),
            GenericArg::Lifetime(r) => GenericArg::Lifetime(r.substitute(sub, ctx)),
            GenericArg::Const(c) => GenericArg::Const(c),
        })
        .collect();
    ctx.intern_substitution(new_args)
}

/// Maximum recursion depth for [`ty_struct_eq`] and friends. Beyond this we
/// conservatively return "not proven equal" rather than risk a stack overflow
/// on pathological deeply-nested recursive types (de-stubbing §2.6).
const MAX_STRUCT_EQ_DEPTH: usize = 256;

/// Structural (interning-independent) equality of two types.
///
/// `Ty`/`Substitution`/`Region` equality is by interned handle, but HRTB
/// instantiation re-interns substituted types, so two structurally identical
/// types can carry different handles. This recurses through the type
/// structure (including substitution arguments) so identity coercion can be
/// proven for substituted types. A `depth` budget bounds the recursion.
fn ty_struct_eq(a: Ty, b: Ty, ctx: &TyCtx, depth: usize) -> bool {
    if depth >= MAX_STRUCT_EQ_DEPTH {
        // Pathological nesting: give up rather than overflow the stack. The
        // caller treats a `false` here as "not proven equal", which is the
        // safe conservative outcome for HRTB identity coercion.
        return false;
    }
    match (ctx.ty_kind(a), ctx.ty_kind(b)) {
        (TyKind::Ref(ra, ia, ma), TyKind::Ref(rb, ib, mb)) => {
            ra == rb && ma == mb && ty_struct_eq(*ia, *ib, ctx, depth + 1)
        }
        (TyKind::RawPtr(ia, ma), TyKind::RawPtr(ib, mb)) => {
            ma == mb && ty_struct_eq(*ia, *ib, ctx, depth + 1)
        }
        (TyKind::Slice(ia), TyKind::Slice(ib)) => ty_struct_eq(*ia, *ib, ctx, depth + 1),
        (TyKind::Array(ia, ca), TyKind::Array(ib, cb)) => {
            ca == cb && ty_struct_eq(*ia, *ib, ctx, depth + 1)
        }
        (TyKind::Tuple(sa), TyKind::Tuple(sb)) => substs_struct_eq(*sa, *sb, ctx, depth + 1),
        (TyKind::Adt(ida, sa), TyKind::Adt(idb, sb)) => {
            ida == idb && substs_struct_eq(*sa, *sb, ctx, depth + 1)
        }
        (TyKind::FnDef(ida, sa), TyKind::FnDef(idb, sb)) => {
            ida == idb && substs_struct_eq(*sa, *sb, ctx, depth + 1)
        }
        (TyKind::Closure(ida, sa), TyKind::Closure(idb, sb)) => {
            ida == idb && substs_struct_eq(*sa, *sb, ctx, depth + 1)
        }
        (TyKind::Opaque(ida, sa), TyKind::Opaque(idb, sb)) => {
            ida == idb && substs_struct_eq(*sa, *sb, ctx, depth + 1)
        }
        (TyKind::FnPtr(sa), TyKind::FnPtr(sb)) => {
            sa.c_variadic == sb.c_variadic
                && sa.unsafety == sb.unsafety
                && sa.abi == sb.abi
                && substs_struct_eq(sa.inputs, sb.inputs, ctx, depth + 1)
                && ty_struct_eq(sa.output, sb.output, ctx, depth + 1)
        }
        (TyKind::Dynamic(pa, ra), TyKind::Dynamic(pb, rb)) => {
            ra == rb && preds_struct_eq(pa, pb, ctx, depth + 1)
        }
        (TyKind::Projection(pa), TyKind::Projection(pb)) => {
            pa.trait_ref.def_id == pb.trait_ref.def_id
                && substs_struct_eq(pa.trait_ref.substs, pb.trait_ref.substs, ctx, depth + 1)
                && pa.item_name == pb.item_name
        }
        (TyKind::Int(a), TyKind::Int(b)) => a == b,
        (TyKind::Uint(a), TyKind::Uint(b)) => a == b,
        (TyKind::Float(a), TyKind::Float(b)) => a == b,
        (TyKind::Bool, TyKind::Bool) => true,
        (TyKind::Char, TyKind::Char) => true,
        (TyKind::String, TyKind::String) => true,
        (TyKind::Never, TyKind::Never) => true,
        (TyKind::Unit, TyKind::Unit) => true,
        (TyKind::Param(a), TyKind::Param(b)) => a == b,
        (TyKind::Infer(_), TyKind::Infer(_)) => false,
        (TyKind::Error(_), TyKind::Error(_)) | (TyKind::Unknown, TyKind::Unknown) => true,
        (TyKind::Bound(_, _), TyKind::Bound(_, _)) => false,
        _ => false,
    }
}

fn substs_struct_eq(sa: Substitution, sb: Substitution, ctx: &TyCtx, depth: usize) -> bool {
    let a = ctx.substitution_args(sa);
    let b = ctx.substitution_args(sb);
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(ga, gb)| match (ga, gb) {
            (GenericArg::Ty(ta), GenericArg::Ty(tb)) => ty_struct_eq(*ta, *tb, ctx, depth + 1),
            (GenericArg::Lifetime(ra), GenericArg::Lifetime(rb)) => ra == rb,
            (GenericArg::Const(ca), GenericArg::Const(cb)) => ca == cb,
            _ => false,
        })
}

fn preds_struct_eq(
    pa: &glyim_type::Binder<Box<[glyim_type::Predicate]>>,
    pb: &glyim_type::Binder<Box<[glyim_type::Predicate]>>,
    ctx: &TyCtx,
    depth: usize,
) -> bool {
    let a = &pa.value;
    let b = &pb.value;
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(p, q)| pred_struct_eq(p, q, ctx, depth + 1))
}

fn pred_struct_eq(
    p: &glyim_type::Predicate,
    q: &glyim_type::Predicate,
    ctx: &TyCtx,
    depth: usize,
) -> bool {
    match (p, q) {
        (Predicate::Trait(tp), Predicate::Trait(tq)) => {
            tp.trait_ref.def_id == tq.trait_ref.def_id
                && substs_struct_eq(tp.trait_ref.substs, tq.trait_ref.substs, ctx, depth + 1)
                && tp.polarity == tq.polarity
        }
        (Predicate::RegionOutlives(rp), Predicate::RegionOutlives(rq)) => {
            rp.a == rq.a && rp.b == rq.b
        }
        (Predicate::TypeOutlives(tp), Predicate::TypeOutlives(tq)) => {
            ty_struct_eq(tp.ty, tq.ty, ctx, depth + 1) && tp.region == tq.region
        }
        (Predicate::WellFormed(ta), Predicate::WellFormed(tb)) => {
            ty_struct_eq(*ta, *tb, ctx, depth + 1)
        }
        (Predicate::Coerce(a, b), Predicate::Coerce(c, d)) => {
            ty_struct_eq(*a, *c, ctx, depth + 1) && ty_struct_eq(*b, *d, ctx, depth + 1)
        }
        _ => false,
    }
}

/// Returns true if `region` (by structural equality, ignoring the universe)
/// appears anywhere within `ty`. Used to prove reflexive `T: 'r` bounds under
/// HRTB — if `T` contains `'r`, then `T: 'r` holds for every instantiation.
fn region_in_ty(region: &Region, ty: Ty, ctx: &TyCtx) -> bool {
    match ctx.ty_kind(ty) {
        TyKind::Ref(r, inner, _) => r == region || region_in_ty(region, *inner, ctx),
        TyKind::RawPtr(inner, _) => region_in_ty(region, *inner, ctx),
        TyKind::Slice(inner) => region_in_ty(region, *inner, ctx),
        TyKind::Array(inner, _) => region_in_ty(region, *inner, ctx),
        TyKind::Tuple(substs) => ctx
            .substitution_args(*substs)
            .iter()
            .any(|a| matches!(a, GenericArg::Ty(t) if region_in_ty(region, *t, ctx))),
        TyKind::Adt(_, substs)
        | TyKind::FnDef(_, substs)
        | TyKind::Closure(_, substs)
        | TyKind::Opaque(_, substs) => ctx
            .substitution_args(*substs)
            .iter()
            .any(|a| matches!(a, GenericArg::Ty(t) if region_in_ty(region, *t, ctx))),
        TyKind::FnPtr(sig) => {
            ctx.substitution_args(sig.inputs)
                .iter()
                .any(|a| matches!(a, GenericArg::Ty(t) if region_in_ty(region, *t, ctx)))
                || region_in_ty(region, sig.output, ctx)
        }
        TyKind::Dynamic(_, r) => r == region,
        _ => false,
    }
}

/// Returns true if `ty` has any *open* components that prevent a definitive
/// HRTB verdict: an inference variable, a generic type parameter, a
/// late-bound placeholder, an early-bound region parameter, or an inference
/// region. A `Placeholder` region (introduced by HRTB instantiation) is
/// *not* open — it is fully resolved — so `HAS_RE_PLACEHOLDER` is deliberately
/// excluded. Such types cannot be discharged without further context, so the
/// caller should remain `Ambiguous`. Owned/scalar types (which contain no
/// such components) return `false` and are trivially well-formed / outlive
/// every region.
fn ty_has_open_components(ty: Ty, ctx: &TyCtx) -> bool {
    let flags = ctx.ty_flags(ty);
    flags.intersects(
        TypeFlags::HAS_TY_INFER
            | TypeFlags::HAS_TY_PARAM
            | TypeFlags::HAS_TY_PLACEHOLDER
            | TypeFlags::HAS_RE_INFER
            | TypeFlags::HAS_RE_PARAM
            | TypeFlags::HAS_ERROR,
    )
}

/// Returns true if `ty` is concrete and trivially well-formed for HRTB
/// purposes: no open type/region components (no inference vars, generic
/// params, late-bound placeholders, or region variables), and not a
/// `dyn`/projection type whose where-clauses are uncheckable here.
fn ty_is_concrete_well_formed(ty: Ty, ctx: &TyCtx) -> bool {
    if ty_has_open_components(ty, ctx) {
        return false;
    }
    // `dyn Trait` / `impl Trait` (projection) carry where-clauses that this
    // cheap HRTB check cannot verify, so treat them as not-yet-proven.
    !matches!(
        ctx.ty_kind(ty),
        TyKind::Dynamic(_, _) | TyKind::Projection(_)
    )
}

/// Check whether a higher-ranked trait bound is satisfied.
///
/// This function:
/// 1. Instantiates the binder with placeholders in `ctx_mut`
/// 2. Freezes `ctx_mut` into a `TyCtx`
/// 3. Checks the instantiated predicate against the solver
///
/// **Important:** This consumes `ctx_mut` (via freeze) because the solver
/// requires a frozen `TyCtx`. Returns `(SolverResult, TyCtx)` so the
/// caller can reuse the frozen context.
pub fn check_hrtb(
    binder: &Binder<Predicate>,
    solver: &mut dyn crate::solver::TraitSolver,
    infer: &mut crate::InferenceTable,
    mut ctx_mut: TyCtxMut,
) -> (crate::solver::SolverResult, TyCtx) {
    // Instantiate the binder with placeholders in the caller's context
    let instantiation = instantiate_binder_with_placeholders(binder, infer, &mut ctx_mut);

    // Freeze the context so the solver can read the types
    let ctx = ctx_mut.freeze();

    let result = match &instantiation.value {
        Predicate::Trait(tp) => solver.can_prove(&ctx, tp),
        Predicate::RegionOutlives(rp) => {
            // Check that the placeholder regions satisfy outlives.
            // For HRTB, we need to ensure that for all regions, a outlives b.
            // Cheap-win cases that are *trivially* provable everywhere:
            //   * reflexivity (`a == b`) — every region outlives itself;
            //   * either side is `'static` — `'static` outlives everything and
            //     is outlived by everything.
            // Anything genuinely open (two distinct placeholders or a
            // placeholder vs. an unrelated early-bound region) stays
            // Ambiguous rather than being falsely proven.
            match (&rp.a, &rp.b) {
                _ if rp.a == rp.b => crate::solver::SolverResult::Proven,
                (Region::Placeholder(_), Region::Static) => crate::solver::SolverResult::Proven,
                (Region::Static, Region::Placeholder(_)) => crate::solver::SolverResult::Proven,
                (Region::Static, Region::Static) => crate::solver::SolverResult::Proven,
                _ => crate::solver::SolverResult::Ambiguous,
            }
        }
        Predicate::TypeOutlives(tp) => {
            // `T: 'r` is provable when `'r` is `'static`, or when `T` *contains*
            // `'r` (the bound is reflexive), or when `T` is an owned/scalar type
            // that contains no non-static regions at all (it trivially
            // outlives every region). It stays Ambiguous when `T` carries
            // unresolved inference variables or regions it does not itself
            // contain, since those cannot be discharged under HRTB.
            if matches!(tp.region, Region::Static) || region_in_ty(&tp.region, tp.ty, &ctx) {
                crate::solver::SolverResult::Proven
            } else {
                // No inference/placeholder/param type vars, and no region
                // variables anywhere -> owned type, provably outlives all.
                if ty_has_open_components(tp.ty, &ctx) {
                    crate::solver::SolverResult::Ambiguous
                } else {
                    crate::solver::SolverResult::Proven
                }
            }
        }
        Predicate::WellFormed(ty) => {
            // Well-formedness of a concrete type (no generic params, no
            // late-bound placeholders, no inference variables, no
            // `dyn`/projection components whose bounds are uncheckable) is not
            // actually ambiguous — it is simply true. Only types with open
            // components (unresolved inference vars, generic params whose
            // bounds haven't been checked, or `dyn`/projection positions whose
            // where-clauses are pending) remain Ambiguous.
            if ty_is_concrete_well_formed(*ty, &ctx) {
                crate::solver::SolverResult::Proven
            } else {
                crate::solver::SolverResult::Ambiguous
            }
        }
        Predicate::Coerce(a, b) => {
            // Identity coercion (`a` and `b` are structurally equal types) is
            // always valid. Note: `Ty` equality is by interned index, and
            // HRTB instantiation re-interns substituted types, so two
            // structurally identical types may carry different `Ty` handles.
            // Compare via `TyKind` (structural) rather than relying on
            // `can_coerce`'s index-based `a == b` identity check. Genuinely
            // open higher-ranked coercions (and non-identity coercions the
            // existing rules reject) stay Ambiguous.
            if ty_struct_eq(*a, *b, &ctx, 0) || crate::solver::can_coerce(&ctx, *a, *b) {
                crate::solver::SolverResult::Proven
            } else {
                crate::solver::SolverResult::Ambiguous
            }
        }
    };

    (result, ctx)
}

/// `instantiate_hrtb_predicate`.
pub fn instantiate_hrtb_predicate(
    binder: &Binder<Predicate>,
    infer: &mut crate::InferenceTable,
    ctx: &mut TyCtxMut,
) -> PlaceholderInstantiation<Predicate> {
    instantiate_binder_with_placeholders(binder, infer, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyim_core::primitives::Mutability;

    #[test]
    fn test_placeholder_region_creation() {
        let mut ctx = glyim_test::test_ty_ctx();
        let mut infer = crate::InferenceTable::new();

        let bound_vars: Box<[BoundVariableKind]> = Box::new([
            BoundVariableKind::Region(BoundRegionKind::BrAnon(0)),
            BoundVariableKind::Region(BoundRegionKind::BrAnon(1)),
        ]);

        let binder = Binder::bind(
            Region::LateBound(DebruijnIndex::INNERMOST, 0, BoundRegionKind::BrAnon(0)),
            bound_vars,
        );

        let inst = instantiate_binder_with_placeholders(&binder, &mut infer, &mut ctx);
        assert_eq!(inst.placeholders.len(), 2);
        assert_eq!(inst.universe, UniverseIndex(1));
    }

    #[test]
    fn test_substitute_bound_region_in_ref() {
        let mut ctx = glyim_test::test_ty_ctx();
        let mut infer = crate::InferenceTable::new();

        let bound_vars: Box<[BoundVariableKind]> =
            Box::new([BoundVariableKind::Region(BoundRegionKind::BrAnon(0))]);

        let bound_region =
            Region::LateBound(DebruijnIndex::INNERMOST, 0, BoundRegionKind::BrAnon(0));
        let i32_ty = ctx.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
        let ref_ty = ctx.mk_ref(bound_region.clone(), i32_ty, Mutability::Not);

        let binder = Binder::bind(ref_ty, bound_vars);
        let inst = instantiate_binder_with_placeholders(&binder, &mut infer, &mut ctx);

        match ctx.ty_kind(inst.value) {
            TyKind::Ref(region, _, _) => {
                assert!(
                    matches!(region, Region::Placeholder(_)),
                    "Bound region should be replaced with placeholder, got {region:?}"
                );
            }
            other => panic!("Expected Ref type, got {other:?}"),
        }
    }

    #[test]
    fn test_substitute_preserves_static_region() {
        let mut ctx = glyim_test::test_ty_ctx();
        let mut infer = crate::InferenceTable::new();

        let bound_vars: Box<[BoundVariableKind]> =
            Box::new([BoundVariableKind::Region(BoundRegionKind::BrAnon(0))]);

        let i32_ty = ctx.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
        let ref_ty = ctx.mk_ref(Region::Static, i32_ty, Mutability::Not);

        let binder = Binder::bind(ref_ty, bound_vars);
        let inst = instantiate_binder_with_placeholders(&binder, &mut infer, &mut ctx);

        match ctx.ty_kind(inst.value) {
            TyKind::Ref(region, _, _) => {
                assert!(
                    matches!(region, Region::Static),
                    "Static region should be preserved, got {region:?}"
                );
            }
            other => panic!("Expected Ref type, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod mutation_strength_tests {
    use super::*;
    use crate::solver::TraitSolver;
    use glyim_core::def_id::{AdtId, ClosureId, FnDefId, OpaqueTyId, TraitDefId};
    use glyim_core::primitives::{Abi, FloatTy, IntTy, Mutability, Safety, UintTy};
    use glyim_type::{
        BoundTy, BoundTyKind, FnSig, GenericArg, ImplPolarity, ParamTy, PlaceholderRegion,
        Predicate, ProjectionTy, RegionOutlivesPredicate, TraitPredicate, TraitRef,
        TypeOutlivesPredicate, UniverseIndex,
    };

    fn i32(ctx: &mut TyCtxMut) -> Ty {
        ctx.mk_ty(TyKind::Int(IntTy::I32))
    }

    fn bound_region() -> Region {
        Region::LateBound(DebruijnIndex::INNERMOST, 0, BoundRegionKind::BrAnon(0))
    }

    fn subst_map(region_map: Vec<Region>) -> BoundVarSubstitution {
        let has_placeholders = !region_map.is_empty();
        BoundVarSubstitution {
            region_map,
            has_placeholders,
        }
    }

    fn trait_pred(ctx: &mut TyCtxMut, arg: Ty) -> Predicate {
        let substs = ctx.intern_substitution(vec![GenericArg::Ty(arg)]);
        Predicate::Trait(TraitPredicate {
            trait_ref: TraitRef {
                def_id: TraitDefId::from_usize(7),
                substs,
            },
            polarity: ImplPolarity::Positive,
        })
    }

    fn fn_sig(ctx: &mut TyCtxMut, input: Ty, output: Ty) -> FnSig {
        FnSig {
            inputs: ctx.intern_substitution(vec![GenericArg::Ty(input)]),
            output,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        }
    }

    fn pred_binder(pred: Predicate) -> Binder<Box<[Predicate]>> {
        Binder::bind(
            Box::new([pred]) as Box<[Predicate]>,
            Box::new([BoundVariableKind::Region(BoundRegionKind::BrAnon(0))]),
        )
    }

    #[test]
    fn build_region_substitution_mixed_binder_and_truncation() {
        let bound_vars = vec![
            BoundVariableKind::Ty(BoundTyKind::Anon),
            BoundVariableKind::Region(BoundRegionKind::BrAnon(0)),
            BoundVariableKind::Const,
            BoundVariableKind::Region(BoundRegionKind::BrAnon(1)),
        ];
        let p0 = PlaceholderRegion {
            universe: UniverseIndex(1),
            bound: BoundRegionKind::BrAnon(0),
            index: 0,
        };
        let p1 = PlaceholderRegion {
            universe: UniverseIndex(1),
            bound: BoundRegionKind::BrAnon(1),
            index: 1,
        };
        let map = build_region_substitution(&bound_vars, &[p0.clone(), p1.clone()]);
        assert_eq!(map.region_map.len(), 4);
        assert_eq!(map.region_map[0], Region::Erased);
        assert_eq!(map.region_map[1], Region::Placeholder(p0.clone()));
        assert_eq!(map.region_map[2], Region::Erased);
        assert_eq!(map.region_map[3], Region::Placeholder(p1.clone()));
        assert!(map.has_placeholders);

        // Fewer placeholders than region vars: the second region slot must
        // take the `Erased` fallback (and must not index out of bounds).
        let map = build_region_substitution(&bound_vars, &[]);
        assert!(!map.has_placeholders);
        assert_eq!(map.region_map[1], Region::Erased);
        assert_eq!(map.region_map[3], Region::Erased);

        let map = build_region_substitution(
            &[
                BoundVariableKind::Region(BoundRegionKind::BrAnon(0)),
                BoundVariableKind::Region(BoundRegionKind::BrAnon(1)),
            ],
            std::slice::from_ref(&p0),
        );
        assert_eq!(map.region_map[0], Region::Placeholder(p0.clone()));
        assert_eq!(map.region_map[1], Region::Erased);
    }

    #[test]
    fn bound_var_substitution_empty_is_unfilled() {
        let empty = BoundVarSubstitution::empty();
        assert!(empty.region_map.is_empty());
        assert!(!empty.has_placeholders);
    }

    #[test]
    fn substitute_region_cases() {
        let mut ctx = glyim_test::test_ty_ctx();
        let sub = subst_map(vec![Region::Static]);
        assert_eq!(bound_region().substitute(&sub, &mut ctx), Region::Static);
        // Index out of range returns the original region.
        assert_eq!(
            bound_region().substitute(&subst_map(vec![]), &mut ctx),
            bound_region()
        );
        // Non-late-bound regions are left alone.
        assert_eq!(
            Region::EarlyBound(glyim_type::EarlyBoundRegion {
                index: 0,
                name: ctx.resolver().intern("'a"),
            })
            .substitute(&sub, &mut ctx),
            Region::EarlyBound(glyim_type::EarlyBoundRegion {
                index: 0,
                name: ctx.resolver().intern("'a"),
            })
        );
    }

    #[test]
    fn substitute_ty_every_structural_arm() {
        let mut ctx = glyim_test::test_ty_ctx();
        let sub = subst_map(vec![Region::Static]);
        let i32 = i32(&mut ctx);
        let lb = bound_region();
        let idx_ref = ctx.mk_ref(lb.clone(), i32, Mutability::Not);

        fn has_static_ref(ctx: &TyCtx, ty: Ty) -> bool {
            match ctx.ty_kind(ty) {
                TyKind::Ref(r, inner, _) => *r == Region::Static || has_static_ref(ctx, *inner),
                TyKind::RawPtr(inner, _) | TyKind::Slice(inner) | TyKind::Array(inner, _) => {
                    has_static_ref(ctx, *inner)
                }
                TyKind::Tuple(sub)
                | TyKind::Adt(_, sub)
                | TyKind::FnDef(_, sub)
                | TyKind::Closure(_, sub)
                | TyKind::Opaque(_, sub) => ctx
                    .substitution_args(*sub)
                    .iter()
                    .any(|a| matches!(a, GenericArg::Ty(t) if has_static_ref(ctx, *t))),
                TyKind::FnPtr(sig) => {
                    ctx.substitution_args(sig.inputs)
                        .iter()
                        .any(|a| matches!(a, GenericArg::Ty(t) if has_static_ref(ctx, *t)))
                        || has_static_ref(ctx, sig.output)
                }
                TyKind::Projection(p) => ctx
                    .substitution_args(p.trait_ref.substs)
                    .iter()
                    .any(|a| matches!(a, GenericArg::Ty(t) if has_static_ref(ctx, *t))),
                _ => false,
            }
        }
        let check_substituted = |ctx: &mut TyCtxMut, ty: Ty| {
            let out = ty.substitute(&sub, ctx);
            let is_static = match ctx.ty_kind(out) {
                TyKind::Ref(Region::Static, ..) => true,
                _ => has_static_ref(&ctx.freeze(), out),
            };
            assert!(is_static, "expected substituted static region in {out:?}");
        };

        let init_ref = ctx.mk_ref(lb.clone(), i32, Mutability::Not);
        check_substituted(&mut ctx, init_ref);

        let raw = ctx.mk_ty(TyKind::RawPtr(idx_ref, Mutability::Not));
        check_substituted(&mut ctx, raw);

        let slice = ctx.mk_ty(TyKind::Slice(idx_ref));
        check_substituted(&mut ctx, slice);

        let len = Const {
            kind: ConstKind::Uint(2),
            ty: ctx.mk_ty(TyKind::Uint(UintTy::Usize)),
        };
        let arr = ctx.mk_ty(TyKind::Array(idx_ref, len.clone()));
        check_substituted(&mut ctx, arr);

        let tuple_sub = ctx.intern_substitution(vec![GenericArg::Ty(idx_ref)]);
        let tuple = ctx.mk_ty(TyKind::Tuple(tuple_sub));
        check_substituted(&mut ctx, tuple);

        let adt_sub = ctx.intern_substitution(vec![GenericArg::Ty(idx_ref)]);
        let adt = ctx.mk_ty(TyKind::Adt(AdtId::from_usize(3), adt_sub));
        check_substituted(&mut ctx, adt);

        let fn_sub = ctx.intern_substitution(vec![GenericArg::Ty(idx_ref)]);
        let fn_def = ctx.mk_ty(TyKind::FnDef(FnDefId::from_usize(4), fn_sub));
        check_substituted(&mut ctx, fn_def);

        let clo_sub = ctx.intern_substitution(vec![GenericArg::Ty(idx_ref)]);
        let clo = ctx.mk_ty(TyKind::Closure(ClosureId::from_usize(5), clo_sub));
        check_substituted(&mut ctx, clo);

        let opq_sub = ctx.intern_substitution(vec![GenericArg::Ty(idx_ref)]);
        let opq = ctx.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(6), opq_sub));
        check_substituted(&mut ctx, opq);

        let sig = fn_sig(&mut ctx, idx_ref, idx_ref);
        let fn_ptr = ctx.mk_ty(TyKind::FnPtr(sig));
        let out = fn_ptr.substitute(&sub, &mut ctx);
        match ctx.ty_kind(out) {
            TyKind::FnPtr(sig) => {
                let inputs = ctx.substitution_args(sig.inputs).to_vec();
                let output = sig.output;
                assert!(
                    matches!(inputs[0], GenericArg::Ty(t) if matches!(ctx.ty_kind(t), TyKind::Ref(Region::Static, ..)))
                );
                assert!(matches!(
                    ctx.ty_kind(output),
                    TyKind::Ref(Region::Static, ..)
                ));
            }
            other => panic!("expected FnPtr, got {other:?}"),
        }

        let inner_pred = trait_pred(&mut ctx, idx_ref);
        let dynamic = ctx.mk_ty(TyKind::Dynamic(pred_binder(inner_pred), lb.clone()));
        let out = dynamic.substitute(&sub, &mut ctx);
        match ctx.ty_kind(out) {
            TyKind::Dynamic(_, r) => assert_eq!(r, &Region::Static),
            other => panic!("expected Dynamic, got {other:?}"),
        }

        let proj_name = ctx.resolver().intern("Item");
        let proj_sub = ctx.intern_substitution(vec![GenericArg::Ty(idx_ref)]);
        let proj = ctx.mk_ty(TyKind::Projection(ProjectionTy {
            trait_ref: TraitRef {
                def_id: TraitDefId::from_usize(7),
                substs: proj_sub,
            },
            item_name: proj_name,
        }));
        let out = proj.substitute(&sub, &mut ctx);
        match ctx.ty_kind(out) {
            TyKind::Projection(p) => {
                let args = ctx.substitution_args(p.trait_ref.substs).to_vec();
                assert!(
                    matches!(args[0], GenericArg::Ty(t) if matches!(ctx.ty_kind(t), TyKind::Ref(Region::Static, ..)))
                );
            }
            other => panic!("expected Projection, got {other:?}"),
        }

        let bound_ty = ctx.mk_ty(TyKind::Bound(
            0,
            BoundTy {
                var: 0,
                kind: BoundTyKind::Anon,
            },
        ));
        assert_eq!(bound_ty.substitute(&sub, &mut ctx), bound_ty);

        // Default arm: scalar kinds are returned unchanged.
        assert_eq!(i32.substitute(&sub, &mut ctx), i32);

        // Reference type with a static region stays static (keeps Ref arm
        // reachable with a non-placeholder).
        let static_ref = ctx.mk_ref(Region::Static, i32, Mutability::Mut);
        let out = static_ref.substitute(&sub, &mut ctx);
        assert_eq!(out, static_ref);
    }

    #[test]
    fn substitute_predicate_all_variants() {
        let mut ctx = glyim_test::test_ty_ctx();
        let sub = subst_map(vec![Region::Static]);
        let i32 = i32(&mut ctx);
        let lb = bound_region();
        let idx_ref = ctx.mk_ref(lb.clone(), i32, Mutability::Not);

        match trait_pred(&mut ctx, idx_ref).substitute(&sub, &mut ctx) {
            Predicate::Trait(tp) => {
                let args = ctx.substitution_args(tp.trait_ref.substs).to_vec();
                assert!(
                    matches!(args[0], GenericArg::Ty(t) if matches!(ctx.ty_kind(t), TyKind::Ref(Region::Static, ..)))
                );
            }
            other => panic!("expected Trait, got {other:?}"),
        }

        let ro = Predicate::RegionOutlives(RegionOutlivesPredicate {
            a: lb.clone(),
            b: lb.clone(),
        });
        match ro.substitute(&sub, &mut ctx) {
            Predicate::RegionOutlives(rp) => {
                assert_eq!(rp.a, Region::Static);
                assert_eq!(rp.b, Region::Static);
            }
            other => panic!("expected RegionOutlives, got {other:?}"),
        }

        let to = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: idx_ref,
            region: lb.clone(),
        });
        match to.substitute(&sub, &mut ctx) {
            Predicate::TypeOutlives(tp) => {
                assert_eq!(tp.region, Region::Static);
                assert!(matches!(
                    ctx.ty_kind(tp.ty),
                    TyKind::Ref(Region::Static, ..)
                ));
            }
            other => panic!("expected TypeOutlives, got {other:?}"),
        }

        match Predicate::WellFormed(idx_ref).substitute(&sub, &mut ctx) {
            Predicate::WellFormed(t) => {
                assert!(matches!(ctx.ty_kind(t), TyKind::Ref(Region::Static, ..)));
            }
            other => panic!("expected WellFormed, got {other:?}"),
        }

        match Predicate::Coerce(idx_ref, i32).substitute(&sub, &mut ctx) {
            Predicate::Coerce(a, b) => {
                assert!(matches!(ctx.ty_kind(a), TyKind::Ref(Region::Static, ..)));
                assert_eq!(b, i32);
            }
            other => panic!("expected Coerce, got {other:?}"),
        }
    }

    #[test]
    fn ty_struct_eq_every_kind_equal_and_unequal() {
        let mut ctx = glyim_test::test_ty_ctx();
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = ctx.mk_ty(TyKind::Uint(UintTy::U32));
        let f32_ty = ctx.mk_ty(TyKind::Float(FloatTy::F32));

        // Build everything before freezing.
        let ref_not = ctx.mk_ref(Region::Static, i32_ty, Mutability::Not);
        let ref_mut = ctx.mk_ref(Region::Static, i32_ty, Mutability::Mut);
        let ref_static_mut = ctx.mk_ref(Region::Static, i32_ty, Mutability::Mut);
        let raw_not = ctx.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
        let raw_mut = ctx.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Mut));
        let slice_i32 = ctx.mk_ty(TyKind::Slice(i32_ty));
        let slice_u32 = ctx.mk_ty(TyKind::Slice(u32_ty));
        let len2 = Const {
            kind: ConstKind::Uint(2),
            ty: ctx.mk_ty(TyKind::Uint(UintTy::Usize)),
        };
        let len3 = Const {
            kind: ConstKind::Uint(3),
            ty: ctx.mk_ty(TyKind::Uint(UintTy::Usize)),
        };
        let arr2 = ctx.mk_ty(TyKind::Array(i32_ty, len2.clone()));
        let arr3 = ctx.mk_ty(TyKind::Array(i32_ty, len3));
        let tuple_sub = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let tuple_sub2 = ctx.intern_substitution(vec![GenericArg::Ty(u32_ty)]);
        let tuple = ctx.mk_ty(TyKind::Tuple(tuple_sub));
        let tuple2 = ctx.mk_ty(TyKind::Tuple(tuple_sub2));
        let adt_sub = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let adt_a = ctx.mk_ty(TyKind::Adt(AdtId::from_usize(1), adt_sub));
        let adt_sub2 = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let adt_b = ctx.mk_ty(TyKind::Adt(AdtId::from_usize(2), adt_sub2));
        let fn_sub = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let fn_a = ctx.mk_ty(TyKind::FnDef(FnDefId::from_usize(1), fn_sub));
        let fn_sub2 = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let fn_b = ctx.mk_ty(TyKind::FnDef(FnDefId::from_usize(2), fn_sub2));
        let clo_sub = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let clo_a = ctx.mk_ty(TyKind::Closure(ClosureId::from_usize(1), clo_sub));
        let clo_sub2 = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let clo_b = ctx.mk_ty(TyKind::Closure(ClosureId::from_usize(2), clo_sub2));
        let opq_sub = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let opq_a = ctx.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(1), opq_sub));
        let opq_sub2 = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let opq_b = ctx.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(2), opq_sub2));
        let sig = fn_sig(&mut ctx, i32_ty, i32_ty);
        let sig2 = FnSig {
            inputs: ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: true,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let sig3 = FnSig {
            inputs: ctx.intern_substitution(vec![GenericArg::Ty(u32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let fn_ptr = ctx.mk_ty(TyKind::FnPtr(sig));
        let fn_ptr2 = ctx.mk_ty(TyKind::FnPtr(sig2));
        let fn_ptr3 = ctx.mk_ty(TyKind::FnPtr(sig3));
        let dynamic_preds = {
            let p = trait_pred(&mut ctx, i32_ty);
            pred_binder(p)
        };
        let dynamic = ctx.mk_ty(TyKind::Dynamic(dynamic_preds.clone(), Region::Static));
        let dynamic_err = ctx.mk_ty(TyKind::Dynamic(dynamic_preds, Region::Erased));
        let trait_ref = {
            let substs = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
            TraitRef {
                def_id: TraitDefId::from_usize(7),
                substs,
            }
        };
        let item_name = ctx.resolver().intern("Item");
        let other_name = ctx.resolver().intern("Other");
        let proj_a = ctx.mk_ty(TyKind::Projection(ProjectionTy {
            trait_ref: trait_ref.clone(),
            item_name,
        }));
        let proj_b = ctx.mk_ty(TyKind::Projection(ProjectionTy {
            trait_ref,
            item_name: other_name,
        }));
        let bool_ty = ctx.mk_ty(TyKind::Bool);
        let char_ty = ctx.mk_ty(TyKind::Char);
        let string_ty = ctx.mk_ty(TyKind::String);
        let never_ty = ctx.mk_ty(TyKind::Never);
        let unit_ty = ctx.mk_ty(TyKind::Unit);
        let param = ctx.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: ctx.resolver().intern("T"),
        }));
        let param2 = ctx.mk_ty(TyKind::Param(ParamTy {
            index: 1,
            name: ctx.resolver().intern("U"),
        }));
        let bound = ctx.mk_ty(TyKind::Bound(
            0,
            BoundTy {
                var: 0,
                kind: BoundTyKind::Anon,
            },
        ));
        let mut infer = crate::InferenceTable::new();
        let var = infer.new_ty_var(&mut ctx);
        let infer_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
        let unknown = Ty::UNKNOWN;
        let err = {
            let mut sink = Vec::new();
            let token = glyim_diag::emit_diag(
                &mut sink,
                glyim_diag::GlyimDiagnostic::type_error(glyim_span::Span::DUMMY, "test error"),
            )
            .unwrap();
            ctx.alloc_error_ty(token)
        };

        let ctx = ctx.freeze();

        let t = |a: Ty, b: Ty| ty_struct_eq(a, b, &ctx, 0);
        assert!(t(ref_not, ref_not));
        assert!(!t(ref_not, ref_mut));
        assert!(!t(ref_not, ref_static_mut));
        assert!(t(raw_not, raw_not));
        assert!(!t(raw_not, raw_mut));
        assert!(t(slice_i32, slice_i32));
        assert!(!t(slice_i32, slice_u32));
        assert!(t(arr2, arr2));
        assert!(!t(arr2, arr3));
        assert!(t(tuple, tuple));
        assert!(!t(tuple, tuple2));
        assert!(t(adt_a, adt_a));
        assert!(!t(adt_a, adt_b));
        assert!(t(fn_a, fn_a));
        assert!(!t(fn_a, fn_b));
        assert!(t(clo_a, clo_a));
        assert!(!t(clo_a, clo_b));
        assert!(t(opq_a, opq_a));
        assert!(!t(opq_a, opq_b));
        assert!(t(fn_ptr, fn_ptr));
        assert!(!t(fn_ptr, fn_ptr2));
        assert!(!t(fn_ptr, fn_ptr3));
        assert!(t(dynamic, dynamic));
        assert!(!t(dynamic, dynamic_err));
        assert!(t(proj_a, proj_a));
        assert!(!t(proj_a, proj_b));
        assert!(t(i32_ty, i32_ty));
        assert!(!t(i32_ty, u32_ty));
        assert!(t(f32_ty, f32_ty));
        assert!(t(bool_ty, bool_ty));
        assert!(!t(bool_ty, char_ty));
        assert!(t(char_ty, char_ty));
        assert!(t(string_ty, string_ty));
        assert!(t(never_ty, never_ty));
        assert!(t(unit_ty, unit_ty));
        assert!(t(param, param));
        assert!(!t(param, param2));
        assert!(!t(infer_ty, infer_ty));
        assert!(t(unknown, unknown));
        assert!(t(err, err));
        assert!(!t(bound, bound));
        // Cross-kind never equal.
        assert!(!t(i32_ty, bool_ty));
        // Depth guard boundary.
        assert!(!ty_struct_eq(i32_ty, i32_ty, &ctx, MAX_STRUCT_EQ_DEPTH));
        assert!(ty_struct_eq(i32_ty, i32_ty, &ctx, MAX_STRUCT_EQ_DEPTH - 1));
    }

    #[test]
    fn ty_struct_eq_depth_advances_through_nesting() {
        let mut ctx = glyim_test::test_ty_ctx();
        let mut ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        for _ in 0..300 {
            ty = ctx.mk_ty(TyKind::Slice(ty));
        }
        let ctx = ctx.freeze();
        assert!(!ty_struct_eq(ty, ty, &ctx, 0));
    }

    #[test]
    fn substs_and_preds_struct_eq_arms() {
        let mut ctx = glyim_test::test_ty_ctx();
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = ctx.mk_ty(TyKind::Uint(UintTy::U32));
        let name = ctx.resolver().intern("'a");
        let const_a = Const {
            kind: ConstKind::Uint(1),
            ty: i32_ty,
        };
        let const_b = Const {
            kind: ConstKind::Uint(2),
            ty: i32_ty,
        };

        let ty_sub1 = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let ty_sub2 = ctx.intern_substitution(vec![GenericArg::Ty(u32_ty)]);
        let life_sub1 = ctx.intern_substitution(vec![GenericArg::Lifetime(Region::Static)]);
        let life_sub2 = ctx.intern_substitution(vec![GenericArg::Lifetime(Region::Erased)]);
        let const_sub1 = ctx.intern_substitution(vec![GenericArg::Const(const_a.clone())]);
        let const_sub2 = ctx.intern_substitution(vec![GenericArg::Const(const_b.clone())]);
        let mixed1 = ctx.intern_substitution(vec![
            GenericArg::Ty(i32_ty),
            GenericArg::Lifetime(Region::Static),
        ]);
        let mixed2 = ctx.intern_substitution(vec![
            GenericArg::Ty(i32_ty),
            GenericArg::Lifetime(Region::Static),
        ]);
        let lifetime_ty = ctx.intern_substitution(vec![GenericArg::Lifetime(Region::Static)]);
        let ty_only = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let empty = ctx.intern_substitution(vec![]);

        // Predicates of each shape.
        let make_trait = |ctx: &mut TyCtxMut, arg: Ty| {
            let s = ctx.intern_substitution(vec![GenericArg::Ty(arg)]);
            Predicate::Trait(TraitPredicate {
                trait_ref: TraitRef {
                    def_id: TraitDefId::from_usize(1),
                    substs: s,
                },
                polarity: ImplPolarity::Positive,
            })
        };
        let p_trait = make_trait(&mut ctx, i32_ty);
        let p_trait2 = Predicate::Trait(TraitPredicate {
            trait_ref: TraitRef {
                def_id: TraitDefId::from_usize(2),
                substs: ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            },
            polarity: ImplPolarity::Positive,
        });
        let p_ro = Predicate::RegionOutlives(RegionOutlivesPredicate {
            a: Region::Static,
            b: Region::Static,
        });
        let p_ro2 = Predicate::RegionOutlives(RegionOutlivesPredicate {
            a: Region::Static,
            b: Region::Erased,
        });
        let p_to = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: i32_ty,
            region: Region::Static,
        });
        let p_to2 = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: i32_ty,
            region: Region::Erased,
        });
        let p_wf = Predicate::WellFormed(i32_ty);
        let p_wf2 = Predicate::WellFormed(u32_ty);
        let p_co = Predicate::Coerce(i32_ty, i32_ty);
        let p_co2 = Predicate::Coerce(i32_ty, u32_ty);

        let binder = |p: Predicate| pred_binder(p);
        let d1 = ctx.mk_ty(TyKind::Dynamic(binder(p_trait.clone()), Region::Static));
        let d2 = ctx.mk_ty(TyKind::Dynamic(binder(p_trait.clone()), Region::Static));
        let d3 = ctx.mk_ty(TyKind::Dynamic(binder(p_trait2), Region::Static));
        let d4 = ctx.mk_ty(TyKind::Dynamic(binder(p_ro), Region::Static));
        let d5 = ctx.mk_ty(TyKind::Dynamic(binder(p_ro2), Region::Static));
        let d6 = ctx.mk_ty(TyKind::Dynamic(binder(p_to), Region::Static));
        let d7 = ctx.mk_ty(TyKind::Dynamic(binder(p_to2), Region::Static));
        let d8 = ctx.mk_ty(TyKind::Dynamic(binder(p_wf), Region::Static));
        let d9 = ctx.mk_ty(TyKind::Dynamic(binder(p_wf2), Region::Static));
        let d10 = ctx.mk_ty(TyKind::Dynamic(binder(p_co), Region::Static));
        let d11 = ctx.mk_ty(TyKind::Dynamic(binder(p_co2), Region::Static));
        let t1 = ctx.mk_ty(TyKind::Tuple(ty_sub1));
        let t2 = ctx.mk_ty(TyKind::Tuple(ty_sub2));
        let l1 = ctx.mk_ty(TyKind::Tuple(life_sub1));
        let l2 = ctx.mk_ty(TyKind::Tuple(life_sub2));
        let c1 = ctx.mk_ty(TyKind::Tuple(const_sub1));
        let c2 = ctx.mk_ty(TyKind::Tuple(const_sub2));
        let m1 = ctx.mk_ty(TyKind::Tuple(mixed1));
        let m2 = ctx.mk_ty(TyKind::Tuple(mixed2));
        let mt = ctx.mk_ty(TyKind::Tuple(lifetime_ty));
        let mt2 = ctx.mk_ty(TyKind::Tuple(ty_only));
        let e1 = ctx.mk_ty(TyKind::Tuple(empty));
        let empty2 = ctx.intern_substitution(vec![]);
        let e2 = ctx.mk_ty(TyKind::Tuple(empty2));
        let s_ty = ctx.mk_ty(TyKind::String);
        let name_sub = ctx.intern_substitution(vec![GenericArg::Ty(s_ty)]);
        let name_ty = ctx.mk_ty(TyKind::Tuple(name_sub));
        let _ = name;

        let ctx = ctx.freeze();
        let ctx_ref = &ctx;
        let t = |a: Ty, b: Ty| ty_struct_eq(a, b, ctx_ref, 0);
        assert!(t(t1, t1));
        assert!(!t(t1, t2));
        assert!(t(l1, l1));
        assert!(!t(l1, l2));
        assert!(t(c1, c1));
        assert!(!t(c1, c2));
        assert!(t(m1, m2));
        assert!(!t(mt, mt2));
        assert!(t(e1, e2));
        assert!(!t(t1, l1));
        let _ = name_ty;

        // Pred pairs: equal and unequal for each variant.
        assert!(t(d1, d2));
        assert!(!t(d1, d3));
        assert!(t(d4, d4));
        assert!(!t(d4, d5));
        assert!(t(d6, d6));
        assert!(!t(d6, d7));
        assert!(t(d8, d8));
        assert!(!t(d8, d9));
        assert!(t(d10, d10));
        assert!(!t(d10, d11));
        // Cross-variant mismatch.
        assert!(!t(d4, d6));
        // Different predicate counts.
        let two = Binder::bind(
            Box::new([p_trait.clone(), p_trait]) as Box<[Predicate]>,
            Box::new([] as [BoundVariableKind; 0]),
        );
        let d_two = ctx.mk_ty(TyKind::Dynamic(two, Region::Static));
        let p_trait3 = {
            let s = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
            Predicate::Trait(TraitPredicate {
                trait_ref: TraitRef {
                    def_id: TraitDefId::from_usize(7),
                    substs: s,
                },
                polarity: ImplPolarity::Positive,
            })
        };
        let none = Binder::bind(
            Box::new([] as [Predicate; 0]) as Box<[Predicate]>,
            Box::new([] as [BoundVariableKind; 0]),
        );
        let _ = p_trait3;
        let d_none = ctx.mk_ty(TyKind::Dynamic(none, Region::Static));
        assert!(!t(d_two, d8));
        assert!(!t(d_none, d8));
    }

    #[test]
    fn region_in_ty_walks_all_containers() {
        let mut ctx = glyim_test::test_ty_ctx();
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let r = Region::Static;
        let r_other = Region::Erased;
        let ref_r = ctx.mk_ref(r.clone(), i32_ty, Mutability::Not);
        let ref_other = ctx.mk_ref(r_other.clone(), i32_ty, Mutability::Not);
        let raw_r = ctx.mk_ty(TyKind::RawPtr(ref_r, Mutability::Not));
        let slice_r = ctx.mk_ty(TyKind::Slice(ref_r));
        let len = Const {
            kind: ConstKind::Uint(1),
            ty: i32_ty,
        };
        let arr_r = ctx.mk_ty(TyKind::Array(ref_r, len));
        let sub_r = ctx.intern_substitution(vec![GenericArg::Ty(ref_r)]);
        let tuple_r = ctx.mk_ty(TyKind::Tuple(sub_r));
        let sub_ad = ctx.intern_substitution(vec![GenericArg::Ty(ref_r)]);
        let adt_r = ctx.mk_ty(TyKind::Adt(AdtId::from_usize(1), sub_ad));
        let sub_fn = ctx.intern_substitution(vec![GenericArg::Ty(ref_r)]);
        let fndef_r = ctx.mk_ty(TyKind::FnDef(FnDefId::from_usize(1), sub_fn));
        let sub_cl = ctx.intern_substitution(vec![GenericArg::Ty(ref_r)]);
        let closure_r = ctx.mk_ty(TyKind::Closure(ClosureId::from_usize(1), sub_cl));
        let sub_op = ctx.intern_substitution(vec![GenericArg::Ty(ref_r)]);
        let opaque_r = ctx.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(1), sub_op));
        let sig_input = fn_sig(&mut ctx, ref_r, i32_ty);
        let sig_output = fn_sig(&mut ctx, i32_ty, ref_r);
        let fn_ptr_in = ctx.mk_ty(TyKind::FnPtr(sig_input));
        let fn_ptr_out = ctx.mk_ty(TyKind::FnPtr(sig_output));
        let dyn_pred = pred_binder(trait_pred(&mut ctx, i32_ty));
        let dynamic_r = ctx.mk_ty(TyKind::Dynamic(dyn_pred, r.clone()));
        let name = ctx.resolver().intern("Item");
        let proj_sub = ctx.intern_substitution(vec![GenericArg::Ty(ref_r)]);
        let proj = ctx.mk_ty(TyKind::Projection(ProjectionTy {
            trait_ref: TraitRef {
                def_id: TraitDefId::from_usize(1),
                substs: proj_sub,
            },
            item_name: name,
        }));
        let ctx = ctx.freeze();

        assert!(region_in_ty(&r, ref_r, &ctx));
        assert!(!region_in_ty(&r, ref_other, &ctx));
        assert!(region_in_ty(&r, raw_r, &ctx));
        assert!(region_in_ty(&r, slice_r, &ctx));
        assert!(region_in_ty(&r, arr_r, &ctx));
        assert!(region_in_ty(&r, tuple_r, &ctx));
        assert!(region_in_ty(&r, adt_r, &ctx));
        assert!(region_in_ty(&r, fndef_r, &ctx));
        assert!(region_in_ty(&r, closure_r, &ctx));
        assert!(region_in_ty(&r, opaque_r, &ctx));
        assert!(region_in_ty(&r, fn_ptr_in, &ctx));
        assert!(region_in_ty(&r, fn_ptr_out, &ctx));
        assert!(region_in_ty(&r, dynamic_r, &ctx));
        assert!(!region_in_ty(&r, proj, &ctx));
        assert!(!region_in_ty(&r, i32_ty, &ctx));
        // Direct Ref with different inner still matches its own region.
        let direct_only = ctx.mk_ref(r.clone(), i32_ty, Mutability::Not);
        assert!(region_in_ty(&r, direct_only, &ctx));
    }

    #[test]
    fn open_and_concrete_classification() {
        let mut ctx = glyim_test::test_ty_ctx();
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let param = ctx.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: ctx.resolver().intern("T"),
        }));
        let mut infer = crate::InferenceTable::new();
        let var = infer.new_ty_var(&mut ctx);
        let infer_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
        let region_var = {
            let v = infer.new_region_var(&mut ctx);
            ctx.mk_ref(Region::Var(v), i32_ty, Mutability::Not)
        };
        let placeholder = ctx.mk_ref(
            Region::Placeholder(PlaceholderRegion {
                universe: UniverseIndex(1),
                bound: BoundRegionKind::BrAnon(0),
                index: 0,
            }),
            i32_ty,
            Mutability::Not,
        );
        let dyn_pred = pred_binder(trait_pred(&mut ctx, i32_ty));
        let dyn_ty = ctx.mk_ty(TyKind::Dynamic(dyn_pred, Region::Static));
        let err_ty = {
            let mut sink = Vec::new();
            let token = glyim_diag::emit_diag(
                &mut sink,
                glyim_diag::GlyimDiagnostic::type_error(glyim_span::Span::DUMMY, "test error"),
            )
            .unwrap();
            ctx.alloc_error_ty(token)
        };

        let ctx = ctx.freeze();
        assert!(!ty_has_open_components(i32_ty, &ctx));
        assert!(ty_has_open_components(param, &ctx));
        assert!(ty_has_open_components(infer_ty, &ctx));
        assert!(ty_has_open_components(region_var, &ctx));
        assert!(ty_has_open_components(err_ty, &ctx));
        assert!(!ty_has_open_components(placeholder, &ctx));

        assert!(ty_is_concrete_well_formed(i32_ty, &ctx));
        assert!(!ty_is_concrete_well_formed(dyn_ty, &ctx));
        assert!(!ty_is_concrete_well_formed(param, &ctx));
        let name = ctx.resolver().intern("Item");
        let proj = ctx.mk_ty(TyKind::Projection(ProjectionTy {
            trait_ref: TraitRef {
                def_id: TraitDefId::from_usize(1),
                substs: ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            },
            item_name: name,
        }));
        assert!(!ty_is_concrete_well_formed(proj, &ctx));
    }

    #[test]
    fn check_hrtb_region_outlives_and_type_outlives() {
        let mut ctx = glyim_test::test_ty_ctx();
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let mut infer = crate::InferenceTable::new();
        let trait_ctx = crate::TraitContext::new();
        let mut solver = crate::SimpleTraitSolver::new(&trait_ctx);
        let ph = Region::Placeholder(PlaceholderRegion {
            universe: UniverseIndex(1),
            bound: BoundRegionKind::BrAnon(0),
            index: 0,
        });

        let check = |pred: Predicate,
                     solver: &mut dyn TraitSolver,
                     infer: &mut crate::InferenceTable,
                     ctx: TyCtxMut| {
            let binder = Binder::bind(pred, Box::new([] as [BoundVariableKind; 0]));
            check_hrtb(&binder, solver, infer, ctx).0
        };

        // Reflexivity, static-placeholder both directions, static-static.
        for (a, b) in [
            (Region::Static, Region::Static),
            (ph.clone(), ph.clone()),
            (ph.clone(), Region::Static),
            (Region::Static, ph.clone()),
        ] {
            let pred = Predicate::RegionOutlives(RegionOutlivesPredicate { a, b });
            assert_eq!(
                check(pred, &mut solver, &mut infer, glyim_test::test_ty_ctx()),
                crate::solver::SolverResult::Proven
            );
        }
        let pred = Predicate::RegionOutlives(RegionOutlivesPredicate {
            a: Region::Erased,
            b: Region::Static,
        });
        assert_eq!(
            check(pred, &mut solver, &mut infer, glyim_test::test_ty_ctx()),
            crate::solver::SolverResult::Ambiguous
        );

        // TypeOutlives: static region, reflexive contained region, concrete
        // owned type, and open type.
        let static_pred = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: i32_ty,
            region: Region::Static,
        });
        assert_eq!(
            check(
                static_pred,
                &mut solver,
                &mut infer,
                glyim_test::test_ty_ctx()
            ),
            crate::solver::SolverResult::Proven
        );
        let mut c = glyim_test::test_ty_ctx();
        let i32_c = c.mk_ty(TyKind::Int(IntTy::I32));
        let ref_r = c.mk_ref(ph.clone(), i32_c, Mutability::Not);
        let contained = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: ref_r,
            region: ph.clone(),
        });
        assert_eq!(
            check(contained, &mut solver, &mut infer, c),
            crate::solver::SolverResult::Proven
        );
        let mut c = glyim_test::test_ty_ctx();
        let param = c.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: c.resolver().intern("T"),
        }));
        let open = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: param,
            region: Region::Static,
        });
        // `'static` short-circuits even for open types.
        assert_eq!(
            check(open, &mut solver, &mut infer, c),
            crate::solver::SolverResult::Proven
        );
        let mut c = glyim_test::test_ty_ctx();
        let param = c.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: c.resolver().intern("T"),
        }));
        let other = Region::Placeholder(PlaceholderRegion {
            universe: UniverseIndex(1),
            bound: BoundRegionKind::BrAnon(1),
            index: 1,
        });
        let open = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: param,
            region: other,
        });
        assert_eq!(
            check(open, &mut solver, &mut infer, c),
            crate::solver::SolverResult::Ambiguous
        );
        let mut c = glyim_test::test_ty_ctx();
        let i32_c = c.mk_ty(TyKind::Int(IntTy::I32));
        let other = Region::Placeholder(PlaceholderRegion {
            universe: UniverseIndex(1),
            bound: BoundRegionKind::BrAnon(1),
            index: 1,
        });
        let concrete = Predicate::TypeOutlives(TypeOutlivesPredicate {
            ty: i32_c,
            region: other,
        });
        assert_eq!(
            check(concrete, &mut solver, &mut infer, c),
            crate::solver::SolverResult::Proven
        );
    }

    #[test]
    fn check_hrtb_wellformed_and_coerce() {
        let trait_ctx = crate::TraitContext::new();
        let mut solver = crate::SimpleTraitSolver::new(&trait_ctx);
        let mut infer = crate::InferenceTable::new();

        let mut c = glyim_test::test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let _param = c.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: c.resolver().intern("T"),
        }));
        let dyn_pred = pred_binder(trait_pred(&mut c, i32_ty));
        let _dyn_ty = c.mk_ty(TyKind::Dynamic(dyn_pred, Region::Static));
        let wf = |pred: Predicate,
                  solver: &mut dyn TraitSolver,
                  infer: &mut crate::InferenceTable,
                  ctx: TyCtxMut| {
            let binder = Binder::bind(pred, Box::new([] as [BoundVariableKind; 0]));
            check_hrtb(&binder, solver, infer, ctx).0
        };
        assert_eq!(
            wf(Predicate::WellFormed(i32_ty), &mut solver, &mut infer, c),
            crate::solver::SolverResult::Proven
        );

        let mut c = glyim_test::test_ty_ctx();
        let param = c.mk_ty(TyKind::Param(ParamTy {
            index: 0,
            name: c.resolver().intern("T"),
        }));
        assert_eq!(
            wf(Predicate::WellFormed(param), &mut solver, &mut infer, c),
            crate::solver::SolverResult::Ambiguous
        );

        let mut c = glyim_test::test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let dyn_pred = pred_binder(trait_pred(&mut c, i32_ty));
        let dyn_ty = c.mk_ty(TyKind::Dynamic(dyn_pred, Region::Static));
        assert_eq!(
            wf(Predicate::WellFormed(dyn_ty), &mut solver, &mut infer, c),
            crate::solver::SolverResult::Ambiguous
        );

        let mut c = glyim_test::test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        assert_eq!(
            wf(
                Predicate::Coerce(i32_ty, i32_ty),
                &mut solver,
                &mut infer,
                c
            ),
            crate::solver::SolverResult::Proven
        );

        let mut c = glyim_test::test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        assert_eq!(
            wf(
                Predicate::Coerce(i32_ty, u32_ty),
                &mut solver,
                &mut infer,
                c
            ),
            crate::solver::SolverResult::Ambiguous
        );

        let mut c = glyim_test::test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let usize_ty = c.mk_ty(TyKind::Uint(UintTy::Usize));
        let slice = c.mk_ty(TyKind::Slice(i32_ty));
        let len = Const {
            kind: ConstKind::Uint(1),
            ty: usize_ty,
        };
        let arr = c.mk_ty(TyKind::Array(i32_ty, len));
        assert_eq!(
            wf(Predicate::Coerce(arr, slice), &mut solver, &mut infer, c),
            crate::solver::SolverResult::Proven
        );
    }

    #[test]
    fn instantiate_hrtb_predicate_returns_value_placeholders_and_universe() {
        let mut ctx = glyim_test::test_ty_ctx();
        let mut infer = crate::InferenceTable::new();
        let lb = bound_region();
        let i32_ty = i32(&mut ctx);
        let ref_ty = ctx.mk_ref(lb.clone(), i32_ty, Mutability::Not);
        let pred = Predicate::WellFormed(ref_ty);
        let binder = Binder::bind(
            pred,
            Box::new([BoundVariableKind::Region(BoundRegionKind::BrAnon(0))]),
        );
        let inst = instantiate_hrtb_predicate(&binder, &mut infer, &mut ctx);
        assert_eq!(inst.placeholders.len(), 1);
        assert_eq!(inst.universe, UniverseIndex(1));
        match inst.value {
            Predicate::WellFormed(t) => {
                assert!(matches!(
                    ctx.ty_kind(t),
                    TyKind::Ref(Region::Placeholder(_), ..)
                ));
            }
            other => panic!("expected WellFormed, got {other:?}"),
        }
    }
}
