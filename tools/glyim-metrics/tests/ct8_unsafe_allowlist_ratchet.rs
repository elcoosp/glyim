//! `CT-8` unsafe-allowlist ratchet — the workspace-level gate for plan `M3.6`.
//!
//! > plan `docs/roadmaps/glyim-master-plan.md` §6, milestone `M3.6` `DoD`:
//! > "`unsafe` outside allow-list = 0" (`CT-8` in §5.2).
//!
//! The plan (§5.2 `CT-8`) names `ledger/unsafe-allowlist.toml` as the
//! single registry of crates permitted to contain `unsafe` (the FFI
//! boundary: `glyim-runtime`, the LLVM FFI shim `glyim-codegen-llvm`,
//! and the proc-macro C-ABI host `glyim-proc-macro`). Every other
//! compiler crate must compile under the workspace `forbid(unsafe_code)`
//! default, so this ratchet's job is the *witness* side of that gate: it
//! counts production `unsafe` items (`unsafe fn` / `unsafe impl` /
//! `unsafe trait` / `unsafe {`) outside the allow-listed crates and fails
//! loudly the moment one reappears. The plan's C2 ("every claim has a
//! witness") applied to the unsafe surface itself — the `forbid` lint
//! refuses new `unsafe` at compile time, this test refuses it at the
//! ratchet level so a crate that sneaks past the lint (an `allow` wedge,
//! a build-script-generated source) still fails CI.
//!
//! The companion schema/loader test
//! (`unsafe_allowlist_schema_round_trips_and_rejects_unknown_fields` in
//! `tools/glyim-metrics/src/lib.rs`) pins the allow-list TOML shape; this
//! test pins the *outcome* against the live workspace.

use std::path::Path;

#[test]
fn ct8_unsafe_outside_allowlist_is_zero() {
    // tools/glyim-metrics -> workspace root
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let allowlist_path = repo_root.join("ledger").join("unsafe-allowlist.toml");
    let allowlist = glyim_metrics::UnsafeAllowlist::load(&allowlist_path)
        .expect("plan M3.6: `ledger/unsafe-allowlist.toml` must exist and parse");
    let outside = glyim_metrics::count_unsafe_outside_allowlist(&repo_root, &allowlist);
    assert_eq!(
        outside.total,
        0,
        "plan M3.6 (CT-8) DoD `unsafe outside allow-list = 0` violated: \
         {} production `unsafe` item(s) remain in non-allow-listed crate(s) — \
         either move the code behind the FFI boundary (the allow-listed \
         crates: {}) or extend `ledger/unsafe-allowlist.toml` with a \
         rationale (gates never weaken, plan C9)",
        outside.total,
        allowlist.allowed_crates().join(", "),
    );
}

#[test]
fn ct8_allowlist_registers_only_ffi_boundary_crates() {
    // The plan's CT-8 target (§5.2): "Target: `glyim-runtime` FFI + a
    // tiny LLVM-FFI shim only". The three compiler-side FFI boundary
    // crates the plan names (`glyim-runtime`, `glyim-codegen-llvm`,
    // `glyim-proc-macro`) plus the one tool-side FFI crate the perf
    // harness needs (`glyim-bench` — a `GlobalAlloc` impl + `libc` for
    // `getrusage`). The allow-list must not silently grow past this:
    // new entries land in the same PR that adds the `unsafe` they cover
    // and the rationale is the review artifact.
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let allowlist_path = repo_root.join("ledger").join("unsafe-allowlist.toml");
    let allowlist = glyim_metrics::UnsafeAllowlist::load(&allowlist_path)
        .expect("plan M3.6: `ledger/unsafe-allowlist.toml` must exist and parse");
    let allowed = allowlist.allowed_crates();
    // The four FFI boundary crates. If a fifth joins, a maintainer must
    // have widened the boundary *and* updated this test — silent
    // widening is exactly the drift the ratchet exists to catch.
    let expected = [
        "glyim-bench",
        "glyim-codegen-llvm",
        "glyim-proc-macro",
        "glyim-runtime",
    ];
    for crate_name in expected {
        assert!(
            allowed.contains(&crate_name),
            "plan CT-8 FFI boundary: `{crate_name}` must be in the allow-list"
        );
    }
    assert_eq!(
        allowed.len(),
        expected.len(),
        "the unsafe allow-list must contain exactly the {n} FFI boundary \
         crates (got {got}: {list:?}); widening the boundary requires \
         updating this test in the same PR — plan C9 (gates never weaken)",
        n = expected.len(),
        got = allowed.len(),
        list = allowed,
    );
}
