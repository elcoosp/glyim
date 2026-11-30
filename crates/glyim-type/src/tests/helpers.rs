use crate::*;
use glyim_core::interner::Interner;

pub(crate) fn test_ty_ctx() -> TyCtxMut {
    TyCtxMut::new(Interner::default())
}

pub(crate) fn test_frozen_ty_ctx() -> TyCtx {
    test_ty_ctx().freeze()
}

pub(crate) fn with_fresh_ty_ctx<F, R>(f: F) -> (TyCtx, R)
where
    F: FnOnce(&mut TyCtxMut) -> R,
{
    let mut ctx_mut = test_ty_ctx();
    let result = f(&mut ctx_mut);
    (ctx_mut.freeze(), result)
}

/// A token-carrying error type minted the production way (CT-2 / plan
/// M3.4): the token comes from an emitted error-severity diagnostic, the
/// arena slot from `TyCtxMut::alloc_error_ty`. The stale-sentinel tests
/// that predate the carrier used `Ty::UNKNOWN` (slot 0) as "an error" —
/// post-carrier that slot is the honest *unknown fill*, which carries no
/// failure fact.
pub(crate) fn alloc_error_ty(ctx: &mut TyCtxMut) -> Ty {
    let mut sink = Vec::new();
    let token = glyim_diag::emit_diag(
        &mut sink,
        glyim_diag::GlyimDiagnostic::type_error(glyim_span::Span::DUMMY, "test: synthetic error"),
    )
    .expect("an error-severity diagnostic must mint a token");
    ctx.alloc_error_ty(token)
}
