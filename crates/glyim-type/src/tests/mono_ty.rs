//! Plan §6 M3.4 / §5.2 CT-4 — `MonoTy`/`NormalizedTy` scaffolding.
//!
//! The master plan's work item pins the acceptance this module encodes:
//!
//! > **M3.4** | … `MonoTy`/`NormalizedTy` scaffolding
//!
//! CT-4 (§5.2) requires the codegen boundary to consume only fully
//! monomorphic, normalized, region-erased types, so `Projection`/`Param`
//! /`Infer` cannot reach LLVM. The scaffolding is the *type-level*
//! first step (M5.3 retargets the backends onto it): a `NormalizedTy`
//! is a type with no inference variables left in it, and a `MonoTy` is
//! a normalized type with no generic parameters, projections, or
//! diagnostics-carrying/unknown forms either. Both are unconstructible
//! except through the validating constructors, so an unnormalized type
//! cannot be wrapped and then silently passed downstream.

use crate::TyVar;
use crate::mono::{MonoError, MonoTy, NormalizedTy};
use crate::substitution::Substitution;
use crate::tests::test_helpers::test_ty_ctx;
use crate::{ParamTy, Ty, TyCtx, TyCtxMut, TyKind};

/// Allocate `kind` in a fresh context and return the frozen context with
/// the allocated handle.
fn frozen_with<F>(f: F) -> (TyCtx, Ty)
where
    F: FnOnce(&mut TyCtxMut) -> Ty,
{
    let mut ctx = test_ty_ctx();
    let ty = f(&mut ctx);
    (ctx.freeze(), ty)
}

#[test]
fn normalized_accepts_fully_zonked_types() {
    let (frozen, unit_ty) = frozen_with(|c| c.mk_ty(TyKind::Unit));
    let normalized =
        NormalizedTy::new(&frozen, unit_ty).expect("a primitive is already normalized");
    assert_eq!(normalized.ty(), unit_ty);
}

#[test]
fn normalized_rejects_inference_variables() {
    let (frozen, infer_ty) =
        frozen_with(|c| c.mk_ty(TyKind::Infer(crate::InferVar::Ty(TyVar::from_usize(0)))));
    assert!(
        NormalizedTy::new(&frozen, infer_ty).is_none(),
        "an unresolved inference variable is not normalized"
    );
}

#[test]
fn mono_accepts_concrete_types() {
    let (frozen, int_ty) = frozen_with(|c| c.mk_ty(TyKind::Bool));
    let normalized = NormalizedTy::new(&frozen, int_ty).expect("a primitive normalizes");
    let mono = MonoTy::from_normalized(&frozen, normalized).expect("a primitive is monomorphic");
    assert_eq!(mono.ty(), int_ty);
}

#[test]
fn mono_rejects_generic_parameters() {
    let (frozen, param_ty) = frozen_with(|c| {
        let name = c.resolver().intern("T");
        c.mk_ty(TyKind::Param(ParamTy { index: 0, name }))
    });
    let normalized = NormalizedTy::new(&frozen, param_ty).expect("a param has no infer vars");
    assert_eq!(
        MonoTy::from_normalized(&frozen, normalized).unwrap_err(),
        MonoError::GenericParam,
        "a generic parameter is not monomorphic"
    );
}

#[test]
fn mono_rejects_projection_types() {
    let (frozen, proj_ty) = frozen_with(|c| {
        let projection = crate::ProjectionTy {
            trait_ref: crate::predicate::TraitRef {
                def_id: glyim_core::TraitDefId::from_usize(0),
                substs: Substitution::empty(),
            },
            item_name: c.resolver().intern("Item"),
        };
        c.mk_ty(TyKind::Projection(projection))
    });
    let normalized = NormalizedTy::new(&frozen, proj_ty).expect("a projection has no infer vars");
    assert_eq!(
        MonoTy::from_normalized(&frozen, normalized).unwrap_err(),
        MonoError::Projection,
        "a projection type must be normalized away before codegen"
    );
}

#[test]
fn mono_rejects_error_and_unknown_forms() {
    let ctx = test_ty_ctx();
    // Unknown fills are not codegen material.
    let unknown_ty = ctx.unknown_ty();
    let frozen = ctx.freeze();
    let normalized_unknown = NormalizedTy::new(&frozen, unknown_ty).expect("unknown is normalized");
    assert_eq!(
        MonoTy::from_normalized(&frozen, normalized_unknown).unwrap_err(),
        MonoError::UnknownTy,
        "an unknown fill cannot reach the codegen boundary"
    );

    // Token-carrying error types are diagnosed failures: they are
    // normalized (nothing to resolve), but they are not monomorphic
    // codegen material — the pipeline must stop on the carried token
    // before M5.3's `CodegenItem` boundary.
    let mut sink = Vec::new();
    let token = glyim_diag::emit_diag(
        &mut sink,
        glyim_diag::GlyimDiagnostic::type_error(glyim_span::Span::DUMMY, "synthetic"),
    )
    .expect("error mints");
    let (frozen, error_ty) = {
        let mut ctx = test_ty_ctx();
        let error_ty = ctx.alloc_error_ty(token);
        (ctx.freeze(), error_ty)
    };
    let normalized_error = NormalizedTy::new(&frozen, error_ty).expect("error is normalized");
    assert_eq!(
        MonoTy::from_normalized(&frozen, normalized_error).unwrap_err(),
        MonoError::ErrorTy,
        "a diagnosed error type must not reach the codegen boundary"
    );
}
