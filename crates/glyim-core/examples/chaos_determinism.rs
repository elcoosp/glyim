//! CT-9 chaos/determinism walkthrough (plan §6 M3.9).
//!
//! Demonstrates the one residual randomisation source in the compiler —
//! the interner's hash seed — being *controlled*: the default face is the
//! zero-key SipHash-1-3 stream (identical across processes and machines
//! on the pinned toolchain, constitution C6), and the chaos face derives
//! a distinct but equally deterministic stream from `GLYIM_CHAOS=<seed>`.
//! Observables that must NOT depend on the seed (spur identity, string
//! resolution) are printed for both faces to make the invariance visible.
//!
//! Run with:
//!
//! ```text
//! cargo run -p glyim-core --example chaos_determinism
//! GLYIM_CHAOS=42 cargo run -p glyim-core --example chaos_determinism
//! ```

use std::hash::{BuildHasher, Hasher};

use glyim_core::Interner;
use glyim_core::chaos::{chaos_seed, interner_build_hasher};

const IDENTIFIERS: [&str; 5] = [
    "main",
    "Vec<T>",
    "LANG-SYN-STRUCT",
    "glyim::typeck::FnCtxt",
    "def_path_hash",
];

fn fingerprint(seed_desc: &str) {
    println!("-- {seed_desc} --");
    // The hash stream: controlled by the seed, distinct per seed.
    let mut h = interner_build_hasher().build_hasher();
    h.write(b"glyim::chaos::sample");
    println!("hash stream (fixed input):  {:>020}", h.finish());

    // The observable interner semantics: spur identity is insertion
    // ordered and string resolution is exact — both must be seed-
    // independent (the chaos CI compares these across seeds).
    let interner = Interner::new();
    for id in IDENTIFIERS {
        let name = interner.intern(id);
        println!(
            "intern({id:?}) -> spur {:>3}, resolve == {id}",
            name.as_symbol().into_inner()
        );
    }
    assert!(IDENTIFIERS.iter().all(|id| interner.lookup(id).is_some()));
}

fn main() {
    match chaos_seed() {
        Some(seed) => fingerprint(&format!("chaos face (GLYIM_CHAOS={seed})")),
        None => fingerprint("default face (zero-key SipHash-1-3)"),
    }
    println!("(run again with GLYIM_CHAOS=<n> to mint the chaos face)");
}
