//! Plan §6 M3.4 / §5.2 CT-2 — the typed error carrier.
//!
//! The master plan's work item pins the acceptance this module encodes:
//!
//! > **M3.4** | `glyim-type`: `Ty::Error(ErrorGuaranteed)`; safe
//! > append-only arena …; `MonoTy`/`NormalizedTy` scaffolding
//!
//! CT-2 (§5.2) makes the silent error type unrepresentable: to construct
//! a `Ty::Error` you must hold an [`ErrorGuaranteed`] minted by an
//! emitted error-severity diagnostic (`glyim-diag` M3.3(a)). The
//! tokenless `Ty::UNKNOWN` sentinel is gone — the "type unknown / not
//! filled in" concept the sentinel used to double for is now the
//! explicit `TyKind::Unknown` variant, which carries no failure fact.
//!
//! The tests below pin the faces of that contract:
//!
//! 1. **Minting** — an error type exists only behind a token produced by
//!    `emit_diag`, and the token can be extracted again for
//!    error-type propagation (`TyCtx::error_guar`).
//! 2. **Interning** — all error types collapse to one arena slot (the
//!    token is zero-sized, so structural equality is preserved), while
//!    unknown keeps its own sentinel slot (`Ty::UNKNOWN`).
//! 3. **Discrimination** — `is_error` is true only for token-carrying
//!    error types; unknown fills, primitives, and never are not errors.
//!    The `HAS_ERROR` flag and the display faces agree.

use crate::tests::test_helpers::{test_ty_ctx, with_fresh_ty_ctx};
use crate::{TyKind, TypeFlags};
use glyim_diag::{ErrorGuaranteed, GlyimDiagnostic, emit_diag};
use glyim_span::Span;

/// Mint a real token the way production code does: emit an error-severity
/// diagnostic into a scratch sink and bind the returned proof.
fn mint_token() -> (ErrorGuaranteed, Vec<GlyimDiagnostic>) {
    let mut sink = Vec::new();
    let token = emit_diag(
        &mut sink,
        GlyimDiagnostic::type_error(Span::DUMMY, "test: synthetic error"),
    )
    .expect("an error-severity diagnostic must mint a token");
    (token, sink)
}

#[test]
fn error_ty_requires_a_minted_token() {
    let (token, sink) = mint_token();
    assert_eq!(sink.len(), 1, "the minting diagnostic was emitted");
    let (frozen, ty) = with_fresh_ty_ctx(|c| c.alloc_error_ty(token));
    assert!(
        matches!(frozen.ty_kind(ty), TyKind::Error(_)),
        "the allocated type is the token-carrying Error kind"
    );
}

#[test]
fn error_types_intern_to_one_slot() {
    let (a, _) = mint_token();
    let (b, _) = mint_token();
    let mut ctx = test_ty_ctx();
    // `ErrorGuaranteed` is a zero-sized proof: two independently minted
    // tokens are structurally equal, so the interner collapses both
    // allocations to the same canonical slot — same behaviour as the old
    // `Ty::UNKNOWN` sentinel, now reached only through a minted token.
    let ty_a = ctx.alloc_error_ty(a);
    let ty_b = ctx.alloc_error_ty(b);
    assert_eq!(ty_a, ty_b, "structural interning collapses error types");
}

#[test]
fn error_guar_extracts_the_carried_token() {
    let (token, _) = mint_token();
    let (frozen, ty) = with_fresh_ty_ctx(|c| c.alloc_error_ty(token));
    assert_eq!(
        frozen.error_guar(ty),
        Some(token),
        "the token flows back out for propagation"
    );
    let int_ty = crate::Ty::I32;
    assert_eq!(
        frozen.error_guar(int_ty),
        None,
        "non-error types carry none"
    );
}

#[test]
fn is_error_is_true_only_for_token_carrying_errors() {
    let (token, _) = mint_token();
    let mut ctx = test_ty_ctx();
    let error_ty = ctx.alloc_error_ty(token);
    let unknown_ty = ctx.unknown_ty();
    let never_ty = ctx.never_ty();
    let frozen = ctx.freeze();
    assert!(frozen.is_error(error_ty));
    assert!(!frozen.is_error(unknown_ty), "unknown is not an error");
    assert!(!frozen.is_error(never_ty));
    assert!(
        matches!(frozen.ty_kind(unknown_ty), TyKind::Unknown),
        "the fill kind is Unknown"
    );
}

#[test]
fn unknown_keeps_the_reserved_sentinel_slot() {
    let ctx = test_ty_ctx();
    // Slot 0 stays reserved — for `Unknown` now, which needs no token.
    assert_eq!(crate::Ty::UNKNOWN, crate::Ty::from_usize(0));
    assert_eq!(ctx.unknown_ty(), crate::Ty::UNKNOWN);
}

#[test]
fn has_error_flag_follows_the_token_kind() {
    let (token, _) = mint_token();
    let mut ctx = test_ty_ctx();
    let error_ty = ctx.alloc_error_ty(token);
    let unknown_ty = ctx.unknown_ty();
    let frozen = ctx.freeze();
    assert!(
        frozen.ty_flags(error_ty).contains(TypeFlags::HAS_ERROR),
        "error types keep the HAS_ERROR flag"
    );
    assert!(
        !frozen.ty_flags(unknown_ty).contains(TypeFlags::HAS_ERROR),
        "unknown fills do not claim an error was reported"
    );
}

#[test]
fn display_faces_distinguish_error_and_unknown() {
    use crate::PrintTy;
    let (token, _) = mint_token();
    let mut ctx = test_ty_ctx();
    let error_ty = ctx.alloc_error_ty(token);
    let unknown_ty = ctx.unknown_ty();
    let frozen = ctx.freeze();
    let _ = unknown_ty;
    assert_eq!(PrintTy::new(error_ty, &frozen).to_string(), "<error>");
    assert_eq!(
        PrintTy::new(frozen.unknown_ty(), &frozen).to_string(),
        "<unknown>"
    );
}
