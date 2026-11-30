//! Plan §6 M3.4 / §5.2 CT-4 — `MonoTy`/`NormalizedTy` scaffolding.
//!
//! CT-4 requires the codegen boundary to consume only fully monomorphic,
//! normalized, region-erased types, so `Projection`/`Param`/`Infer`
//! cannot reach LLVM. This module is the type-level first step of that
//! rule (M5.3 retargets the backends onto `CodegenItem`): a
//! [`NormalizedTy`] is a type with no inference variables left, and a
//! [`MonoTy`] is a normalized type with no generic parameters,
//! projections, or diagnostics-carrying/unknown forms either.
//!
//! Both wrappers are deliberately *not* constructible except through the
//! validating constructors — an unnormalized type cannot be wrapped and
//! then silently passed downstream, and neither wrapper can be forged
//! from a raw `Ty` handle.

use crate::ty::TyKind;
use crate::ty_ctx::TyCtx;
use crate::Ty;

/// Why a type is not fully monomorphic (plan §6 M3.4 / M5.3).
///
/// The error names the exact CT-4 class the offending kind belongs to;
/// M5.3's `CodegenItem` boundary upgrades these to diagnostics with
/// spans, the scaffold keeps them plain so the wrapping sites stay
/// mechanical.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MonoError {
    /// A `TyKind::Infer` variable survived normalization.
    UnresolvedInfer,
    /// A `TyKind::Param` generic parameter reached the boundary.
    GenericParam,
    /// A `TyKind::Bound` binder variable reached the boundary.
    BoundVar,
    /// A `TyKind::Projection` reached the boundary instead of being
    /// normalized to its defining type.
    Projection,
    /// A token-carrying `TyKind::Error` reached the boundary: the
    /// pipeline must stop on the carried `ErrorGuaranteed` first.
    ErrorTy,
    /// A `TyKind::Unknown` fill reached the boundary: the type was never
    /// known, so there is nothing to monomorphize.
    UnknownTy,
}

/// A type with no inference variables left in it.
///
/// The caller must zonk first (`glyim-typeck::zonk` is the production
/// face); the constructor validates that claim instead of trusting it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NormalizedTy {
    ty: Ty,
}

impl NormalizedTy {
    /// Wrap `ty` if it carries no `TyKind::Infer` variable.
    ///
    /// Returns `None` for unresolved inference variables — the caller
    /// then reports "type annotations needed" instead of lowering a
    /// half-resolved type.
    #[must_use]
    pub fn new(ctx: &TyCtx, ty: Ty) -> Option<Self> {
        if walk_has_infer(ctx, ty) {
            None
        } else {
            Some(Self { ty })
        }
    }

    /// The wrapped, inference-free type.
    #[must_use]
    pub fn ty(self) -> Ty {
        self.ty
    }
}

/// A fully monomorphic type: normalized, generic-parameter-free,
/// projection-free, and neither a diagnosed error nor an unknown fill.
///
/// CT-4: this is the type the codegen boundary (M5.3 `CodegenItem`)
/// will accept; `Projection`/`Param`/`Infer`/`Error`/`Unknown` cannot
/// be wrapped, so they cannot reach the backends through it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MonoTy {
    ty: Ty,
}

impl MonoTy {
    /// Wrap a normalized type if it is fully monomorphic.
    ///
    /// # Errors
    /// [`MonoError`] naming the first non-monomorphic form found in the
    /// type's structure (params and projections are searched
    /// recursively through substitutions' component types).
    pub fn from_normalized(ctx: &TyCtx, normalized: NormalizedTy) -> Result<Self, MonoError> {
        let ty = normalized.ty();
        match ctx.ty_kind(ty) {
            TyKind::Infer(_) => Err(MonoError::UnresolvedInfer),
            TyKind::Param(_) => Err(MonoError::GenericParam),
            TyKind::Bound(_, _) => Err(MonoError::BoundVar),
            TyKind::Projection(_) => Err(MonoError::Projection),
            TyKind::Error(_) => Err(MonoError::ErrorTy),
            TyKind::Unknown => Err(MonoError::UnknownTy),
            TyKind::Never
            | TyKind::Unit
            | TyKind::Bool
            | TyKind::Int(_)
            | TyKind::Uint(_)
            | TyKind::Float(_)
            | TyKind::Char
            | TyKind::String
            | TyKind::FnPtr(_)
            | TyKind::Dynamic(_, _) => Ok(Self { ty }),
            // Composite kinds: the monomorphism obligation flows into
            // the component types through the substitution.
            TyKind::Adt(_, substs)
            | TyKind::FnDef(_, substs)
            | TyKind::Closure(_, substs)
            | TyKind::Opaque(_, substs)
            | TyKind::Tuple(substs) => {
                for arg in ctx.substitution_args(*substs) {
                    if let crate::substitution::GenericArg::Ty(component) = arg {
                        check_component(ctx, *component)?;
                    }
                }
                Ok(Self { ty })
            }
            TyKind::Ref(_, inner, _)
            | TyKind::RawPtr(inner, _)
            | TyKind::Slice(inner)
            | TyKind::Array(inner, _) => {
                check_component(ctx, *inner)?;
                Ok(Self { ty })
            }
        }
    }

    /// The wrapped, fully monomorphic type.
    #[must_use]
    pub fn ty(self) -> Ty {
        self.ty
    }
}

/// Validate one composite component (recursion through the kind spine).
fn check_component(ctx: &TyCtx, ty: Ty) -> Result<(), MonoError> {
    match ctx.ty_kind(ty) {
        TyKind::Infer(_) => Err(MonoError::UnresolvedInfer),
        TyKind::Param(_) => Err(MonoError::GenericParam),
        TyKind::Bound(_, _) => Err(MonoError::BoundVar),
        TyKind::Projection(_) => Err(MonoError::Projection),
        TyKind::Error(_) => Err(MonoError::ErrorTy),
        TyKind::Unknown => Err(MonoError::UnknownTy),
        // Leaf kinds are monomorphic as they stand; nested composites
        // recurse through the same component rules via `MonoTy`'s
        // constructor on the wrapper path. Walk the structure directly
        // to keep the check total without re-wrapping.
        TyKind::Never
        | TyKind::Unit
        | TyKind::Bool
        | TyKind::Int(_)
        | TyKind::Uint(_)
        | TyKind::Float(_)
        | TyKind::Char
        | TyKind::String
        | TyKind::FnPtr(_)
        | TyKind::Dynamic(_, _) => Ok(()),
        TyKind::Adt(_, substs)
        | TyKind::FnDef(_, substs)
        | TyKind::Closure(_, substs)
        | TyKind::Opaque(_, substs)
        | TyKind::Tuple(substs) => {
            for arg in ctx.substitution_args(*substs) {
                if let crate::substitution::GenericArg::Ty(component) = arg {
                    check_component(ctx, *component)?;
                }
            }
            Ok(())
        }
        TyKind::Ref(_, inner, _)
        | TyKind::RawPtr(inner, _)
        | TyKind::Slice(inner)
        | TyKind::Array(inner, _) => check_component(ctx, *inner),
    }
}

/// Does `ty` (transitively) contain an unresolved inference variable?
fn walk_has_infer(ctx: &TyCtx, ty: Ty) -> bool {
    match ctx.ty_kind(ty) {
        TyKind::Infer(_) => true,
        TyKind::Never
        | TyKind::Unit
        | TyKind::Bool
        | TyKind::Int(_)
        | TyKind::Uint(_)
        | TyKind::Float(_)
        | TyKind::Char
        | TyKind::String
        | TyKind::Param(_)
        | TyKind::Bound(_, _)
        | TyKind::Projection(_)
        | TyKind::Error(_)
        | TyKind::Unknown
        | TyKind::FnPtr(_)
        | TyKind::Dynamic(_, _) => false,
        TyKind::Adt(_, substs)
        | TyKind::FnDef(_, substs)
        | TyKind::Closure(_, substs)
        | TyKind::Opaque(_, substs)
        | TyKind::Tuple(substs) => ctx
            .substitution_args(*substs)
            .iter()
            .any(|arg| matches!(arg, crate::substitution::GenericArg::Ty(t) if walk_has_infer(ctx, *t))),
        TyKind::Ref(_, inner, _)
        | TyKind::RawPtr(inner, _)
        | TyKind::Slice(inner)
        | TyKind::Array(inner, _) => walk_has_infer(ctx, *inner),
    }
}
