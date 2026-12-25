//! Error-carrier cost harness (plan §6 M3.4 — `Ty::Error(ErrorGuaranteed)`).
//!
//! Dependency-free (`harness = false`), mirroring the `type_arena` bench
//! style. Measures the operations the typed error carrier touched, so the
//! instruction-count gate (`perf/budgets.toml`, plan M2.6/M2.5) sees the
//! real delta of minting token-carrying error types over the old
//! tokenless `Ty::ERROR` sentinel:
//!
//! 1. `alloc_error_ty` cold/hot — minting an error type through a real
//!    `emit_diag` token (structural interning collapses all error types
//!    to one arena slot, exactly like the sentinel did);
//! 2. `error_guar` — the token-extraction face propagation sites use;
//! 3. `is_error`/`is_unresolved` — the guard faces replacing the old
//!    handle comparisons;
//! 4. `MonoTy::from_normalized` — the CT-4 codegen-boundary validation
//!    the scaffolding adds ahead of M5.3.
//!
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-type --bench error_carrier
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_core::interner::Interner;
use glyim_diag::{GlyimDiagnostic, emit_error_diag};
use glyim_span::Span;
use glyim_type::TyCtxMut;
use glyim_type::mono::{MonoTy, NormalizedTy};

fn mint_token() -> glyim_diag::ErrorGuaranteed {
    emit_error_diag(
        &mut Vec::new(),
        GlyimDiagnostic::type_error(Span::DUMMY, "bench: synthetic error"),
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = mint_token();
    let mut ctx = TyCtxMut::new(Interner::default());

    // 1. Minting: cold (fresh interner) vs hot (canonical slot hit).
    let mut mint_ctx = TyCtxMut::new(Interner::default());
    let start = Instant::now();
    for _ in 0..100_000 {
        black_box(mint_ctx.alloc_error_ty(token));
    }
    let mint_hot = start.elapsed();

    let start = Instant::now();
    for _ in 0..100_000 {
        let mut fresh = TyCtxMut::new(Interner::default());
        black_box(fresh.alloc_error_ty(token));
    }
    let mint_cold = start.elapsed();

    // 2. Token extraction.
    let err_ty = ctx.alloc_error_ty(token);
    let start = Instant::now();
    for _ in 0..100_000 {
        black_box(ctx.error_guar(black_box(err_ty)));
    }
    let extract = start.elapsed();

    // 3. Guard faces.
    let start = Instant::now();
    for _ in 0..100_000 {
        black_box(ctx.is_error(black_box(err_ty)));
        black_box(ctx.is_unresolved(black_box(err_ty)));
    }
    let guards = start.elapsed();

    // 4. Codegen-boundary validation (CT-4 scaffold).
    let frozen = ctx.freeze();
    let normalized = NormalizedTy::new(&frozen, err_ty).ok_or("error type is normalized")?;
    let start = Instant::now();
    for _ in 0..100_000 {
        let _ = black_box(MonoTy::from_normalized(&frozen, black_box(normalized)));
    }
    let mono_check = start.elapsed();

    println!("alloc_error_ty hot  : {mint_hot:?} / 100k");
    println!("alloc_error_ty cold : {mint_cold:?} / 100k (fresh interner each)");
    println!("error_guar extract  : {extract:?} / 100k");
    println!("guard faces         : {guards:?} / 100k");
    println!("mono boundary check : {mono_check:?} / 100k");
    Ok(())
}
