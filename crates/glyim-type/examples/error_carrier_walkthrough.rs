//! Consumer walkthrough of the typed error carrier (plan §6 M3.4 / §5.2
//! CT-2) and the `MonoTy`/`NormalizedTy` codegen-boundary scaffolding
//! (CT-4).
//!
//! The story in one file:
//!
//! 1. An error type can only be minted through a real
//!    `ErrorGuaranteed` — produced here by `emit_diag` exactly like a
//!    phase (`typeck`, `solve`) does — and the token comes back out via
//!    `TyCtx::error_guar` for propagation sites.
//! 2. The old tokenless `Ty::ERROR` sentinel is gone; the "no type
//!    known" fill is now the explicit `TyKind::Unknown`, and the guard
//!    faces (`is_error` vs `is_unresolved`) keep the two meanings apart.
//! 3. `MonoTy::from_normalized` rejects every non-monomorphic form at
//!    the boundary the backends read (M5.3 retargets them onto it).
//!
//! Run with:
//!
//! ```text
//! cargo run -p glyim-type --example error_carrier_walkthrough
//! ```

use glyim_core::interner::Interner;
use glyim_diag::{GlyimDiagnostic, emit_error_diag};
use glyim_span::Span;
use glyim_type::mono::{MonoError, MonoTy, NormalizedTy};
use glyim_type::{TyCtxMut, TyKind};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("== glyim-type :: error carrier walkthrough (plan M3.4 / CT-2, CT-4)");

    // ---- 1. Minting: a diagnostic is the only way in. ----
    let mut sink = Vec::new();
    let token = emit_error_diag(
        &mut sink,
        GlyimDiagnostic::type_error(Span::DUMMY, "cannot infer type of `_`"),
    );
    println!("emitted diagnostic: {}", sink[0].message);

    let mut ctx = TyCtxMut::new(Interner::default());
    let err_ty = ctx.alloc_error_ty(token);
    println!(
        "minted error type: {err_ty:?} kind = {:?}",
        ctx.ty_kind(err_ty)
    );

    // ---- 2. Extraction: propagation re-carries the original proof. ----
    let frozen = ctx.freeze();
    match frozen.error_guar(err_ty) {
        Some(recovered) => println!("token extracted again: {recovered:?}"),
        None => unreachable!("an error type always carries its token"),
    }
    println!(
        "is_error(err) = {}, is_unresolved(err) = {}",
        frozen.is_error(err_ty),
        frozen.is_unresolved(err_ty)
    );

    // ---- 3. Unknown is the honest fill (no failure claim). ----
    let unknown = frozen.unknown_ty();
    println!(
        "unknown: kind = {:?}, is_error = {}, is_unresolved = {}",
        frozen.ty_kind(unknown),
        frozen.is_error(unknown),
        frozen.is_unresolved(unknown)
    );

    // ---- 4. The codegen boundary (CT-4 scaffold): what MonoTy accepts. ----
    let unit_normalized =
        NormalizedTy::new(&frozen, frozen.unit_ty()).ok_or("a primitive is normalized")?;
    match MonoTy::from_normalized(&frozen, unit_normalized) {
        Ok(mono) => println!("MonoTy accepted the primitive: {:?}", mono.ty()),
        Err(e) => unreachable!("primitives are monomorphic: {e:?}"),
    }
    let err_normalized =
        NormalizedTy::new(&frozen, err_ty).ok_or("a diagnosed error type is normalized")?;
    match MonoTy::from_normalized(&frozen, err_normalized) {
        Err(MonoError::ErrorTy) => {
            println!("MonoTy rejected the error type: the pipeline must stop on the token first");
        }
        Err(e) => unreachable!("expected MonoError::ErrorTy, got {e:?}"),
        Ok(_) => unreachable!("an error type must not reach codegen"),
    }
    let unknown_normalized = NormalizedTy::new(&frozen, unknown).ok_or("unknown is normalized")?;
    match MonoTy::from_normalized(&frozen, unknown_normalized) {
        Err(MonoError::UnknownTy) => {
            println!("MonoTy rejected the unknown fill: nothing was ever known");
        }
        Err(e) => unreachable!("expected MonoError::UnknownTy, got {e:?}"),
        Ok(_) => unreachable!("an unknown fill must not reach codegen"),
    }

    println!("== done: mint -> carry -> extract -> boundary, no tokenless error types");
    let _ = TyKind::Unknown;
    Ok(())
}
