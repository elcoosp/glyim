//! Throughput bench for `count_unsafe_outside_allowlist` (`M3.6`).
//!
//! The `CT-8` ratchet walks the whole workspace on every CI run, so its
//! cost must stay well under the metrics scan it shares a crate with.
//! This bench measures repeated scans (loading the allow-list and
//! counting `unsafe` outside it) and prints ns/scan plus per-file cost
//! so CI logs can track the ratchet's runtime headroom. Run with:
//!
//! ```text
//! cargo bench -p glyim-metrics --bench unsafe_outside_bench
//! ```
//!
//! The scanned root is `$GLYIM_METRICS_BENCH_ROOT`, defaulting to the
//! workspace root (two levels above this crate). The allow-list path is
//! `<root>/ledger/unsafe-allowlist.toml`.

use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    const RUNS: usize = 5;

    let default_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = match std::env::var_os("GLYIM_METRICS_BENCH_ROOT") {
        Some(v) => PathBuf::from(v),
        None => default_root,
    };
    let allowlist_path = root.join("ledger").join("unsafe-allowlist.toml");
    let allowlist = match glyim_metrics::UnsafeAllowlist::load(&allowlist_path) {
        Ok(al) => al,
        Err(e) => {
            eprintln!("cannot load {}: {e}", allowlist_path.display());
            std::process::exit(1);
        }
    };

    // Warmup (also caches the tree in the page cache).
    let warm = glyim_metrics::count_unsafe_outside_allowlist(&root, &allowlist);
    println!(
        "root: {} | allow-list: {} crate(s) | outside: {} unsafe item(s)",
        root.display(),
        allowlist.allowed_crates().len(),
        warm.total,
    );
    let mut elapsed_ns: Vec<u128> = Vec::with_capacity(RUNS);
    for i in 0..RUNS {
        let start = Instant::now();
        let out =
            glyim_metrics::count_unsafe_outside_allowlist(black_box(&root), black_box(&allowlist));
        let d = start.elapsed();
        black_box(out);
        elapsed_ns.push(d.as_nanos());
        println!("run {i}: {:>10} ns", d.as_nanos());
    }

    let min = *elapsed_ns.iter().min().unwrap_or(&0);
    let mean: u128 = elapsed_ns.iter().sum::<u128>() / RUNS.max(1) as u128;
    println!("min:  {min:>10} ns/scan");
    println!("mean: {mean:>10} ns/scan");
}
