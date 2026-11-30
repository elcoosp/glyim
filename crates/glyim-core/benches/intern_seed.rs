//! Interner seed bench (CT-9 seam, plan M3.9).
//!
//! Dependency-free (`harness = false`), mirroring the other seam benches:
//! pins the per-intern cost of the CT-9 seed-controlled interner hasher.
//! The default (zero-key SipHash-1-3) must stay in the same cost class as
//! the pre-M3.9 `RandomState` interner (same algorithm, fixed keys — the
//! chaos seed adds one `write_u64` per hasher build, visible here as the
//! `chaos-7` face). Run with:
//!
//! ```text
//! cargo bench -p glyim-core --bench intern_seed
//! ```

use std::hash::{BuildHasher, Hasher};
use std::hint::black_box;
use std::time::Instant;

use glyim_core::Interner;
use glyim_core::chaos::SeedBuildHasher;

const ITERATIONS: u32 = 1 << 16;
const SAMPLES: [&str; 8] = [
    "glyim",
    "glyim::typeck",
    "std::vec::Vec<T>",
    "fn foo(&mut self, bar: &str) -> Option<u32>",
    "trait Assoc { type Out; }",
    "LANG-SYN-STRUCT",
    "crates/glyim-lower/src/lower.rs",
    "def_path_hash::blake3::fingerprint",
];

fn bench_face(name: &str, interner: Interner) -> u64 {
    let mut acc = 0u64;
    let start = Instant::now();
    for i in 0..ITERATIONS {
        let s = SAMPLES[(i as usize) % SAMPLES.len()];
        acc = acc.wrapping_add(u64::from(
            black_box(interner.intern(s)).as_symbol().into_inner().get(),
        ));
    }
    let elapsed = start.elapsed();
    println!(
        "{name}: {ITERATIONS} interns in {elapsed:?} ({:.2} ns/int)",
        elapsed.as_nanos() as f64 / f64::from(ITERATIONS)
    );
    acc
}

fn main() {
    // 1. Default face: zero-key SipHash-1-3 (the deterministic default).
    let acc = bench_face("default-zero-key", Interner::new());
    black_box(acc);

    // 2. Explicit-seed faces: the chaos CI harness mints same-corpus
    //    interners under distinct seeds; per-intern cost must be flat
    //    across seeds (the seed is one extra hash write, not a new
    //    algorithm).
    let acc = bench_face("seed-7", Interner::with_seed(7));
    black_box(acc);

    // 3. The raw build-hasher cost (one hasher build + hash) — the delta
    //    between seed 0 and a chaos seed is the mode's entire overhead.
    let start = Instant::now();
    let mut sink = 0u64;
    for i in 0..ITERATIONS {
        let mut h = SeedBuildHasher::from_seed(u64::from(i % 8)).build_hasher();
        h.write(SAMPLES[(i as usize) % SAMPLES.len()].as_bytes());
        sink = sink.wrapping_add(h.finish());
    }
    let elapsed = start.elapsed();
    black_box(sink);
    println!(
        "seeded-hash: {ITERATIONS} hashes in {elapsed:?} ({:.2} ns/hash)",
        elapsed.as_nanos() as f64 / f64::from(ITERATIONS)
    );
}
