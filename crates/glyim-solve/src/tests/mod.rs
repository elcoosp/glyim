mod coerce_tests;
mod coercion_tests;
mod cycle_diagnostic_tests;
mod hrtb;
mod infer_proptests;
mod inference_snapshot_tests;
mod iterator_next_test;
mod mutation_strength;
mod naive_unifier_oracle;
mod projection_occurs_check;
mod projection_unification;
mod solver;
mod solver_regressions;
mod unification;

/// Mint a token-carrying error type the way production code does (CT-2
/// M3.4): emit an error-severity diagnostic into a scratch sink, bind the
/// returned [`glyim_diag::ErrorGuaranteed`] proof, and intern the error
/// type through the sanctioned `TyCtxMut::alloc_error_ty` face. The old
/// `Ty::ERROR` sentinel handle no longer exists, so every test that needs
/// "an unresolved type absorbs without binding" mints a real one.
pub(crate) fn test_error_ty(ctx: &mut glyim_type::TyCtxMut) -> glyim_type::Ty {
    let mut sink = Vec::new();
    let token = glyim_diag::emit_diag(
        &mut sink,
        glyim_diag::GlyimDiagnostic::type_error(
            glyim_span::Span::DUMMY,
            "test: synthetic error for the absorb arm",
        ),
    )
    .expect("an error-severity diagnostic must mint a token");
    let _ = sink;
    ctx.alloc_error_ty(token)
}
