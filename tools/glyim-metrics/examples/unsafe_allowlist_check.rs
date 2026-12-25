//! M3.6 (unsafe-allowlist ratchet) consumer walkthrough: load the
//! `ledger/unsafe-allowlist.toml` FFI boundary registry, count
//! production `unsafe` items outside it across the workspace, and
//! render the verdict the CI gate (`ct8_unsafe_allowlist_ratchet`) pins
//! to zero.
//!
//! The plan (§5.2 `CT-8`, §6 `M3.6`) makes `ledger/unsafe-allowlist.toml`
//! the single registry of crates permitted to contain `unsafe` (the
//! FFI boundary). This example prints the boundary, the per-crate
//! tally outside it, and the `DoD` verdict — the same face the ratchet
//! test asserts against, runnable by hand on any checkout.
//!
//! Run from the repository root:
//!
//! ```text
//! cargo run -p glyim-metrics --example unsafe_allowlist_check
//! ```
//!
//! An optional first argument scans a different directory (the library
//! face takes any root); the allow-list path is `<root>/ledger/unsafe-allowlist.toml`.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."));

    let allowlist_path = root.join("ledger").join("unsafe-allowlist.toml");
    let allowlist = match glyim_metrics::UnsafeAllowlist::load(&allowlist_path) {
        Ok(al) => al,
        Err(e) => {
            eprintln!("cannot load {}: {e}", allowlist_path.display());
            std::process::exit(1);
        }
    };
    println!(
        "unsafe allow-list ({} FFI boundary crate(s)):",
        allowlist.allowed_crates().len()
    );
    for c in allowlist.allowed_crates() {
        println!("  - {c}");
    }

    let outside = glyim_metrics::count_unsafe_outside_allowlist(&root, &allowlist);
    println!("\nunsafe outside the allow-list: {} item(s)", outside.total);
    // Tally by crate so the review artifact names the offending crate, not
    // just a flat count — the ratchet's failure message does the same.
    let mut by_crate: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for e in &outside.entries {
        *by_crate.entry(e.crate_name.as_str()).or_insert(0) += 1;
    }
    for (c, n) in by_crate {
        println!("  {c}: {n}");
    }

    // The plan M3.6 DoD is "`unsafe` outside allow-list = 0": the CI
    // ratchet asserts this; this example prints the verdict.
    let verdict = if outside.total == 0 { "GREEN" } else { "RED" };
    println!("\nplan M3.6 (CT-8) DoD `unsafe outside allow-list = 0`: {verdict}");
    if outside.total != 0 {
        std::process::exit(1);
    }
    Ok(())
}
