//! CT-9 chaos/determinism mode tests (plan §6 M3.9).
//!
//! Plan acceptance line (M3.9 DoD): *"`FxHashMap` in compiler crates = 0;
//! `GLYIM_CHAOS` mode implemented (no randomisation sources yet beyond
//! hash seeds)"*. The one randomisation source at this scope is the
//! interner's hash seed: `lasso::ThreadedRodeo::new()` built with
//! `std::collections::hash_map::RandomState` (`SipHash`, per-instance
//! random keys). The chaos module replaces it with a seed-controlled
//! hasher — zero-key SipHash-1-3 by default (deterministic by
//! construction, constitution C6), seed-derived under `GLYIM_CHAOS=<n>`
//! so CI can prove outputs do not depend on the seed (RG-04).

use crate::chaos::{SeedBuildHasher, interner_build_hasher, parse_chaos_seed};
use std::hash::{BuildHasher, Hasher};

const SAMPLE: &str = "glyim::chaos::determinism::sample";

/// `GLYIM_CHAOS=<n>` parses as a decimal `u64`; empty, garbage, negative
/// and overflowing values are rejected (`None`) so a malformed seed can
/// never silently disable the mode it was meant to enable — the driver
/// reports it, it does not guess.
#[test]
fn parse_chaos_seed_accepts_decimal_u64_only() {
    assert_eq!(parse_chaos_seed("0"), Some(0));
    assert_eq!(parse_chaos_seed("42"), Some(42));
    assert_eq!(parse_chaos_seed("18446744073709551615"), Some(u64::MAX));
    assert_eq!(parse_chaos_seed(""), None, "empty is not a seed");
    assert_eq!(parse_chaos_seed(" 42"), None, "no implicit trimming");
    assert_eq!(parse_chaos_seed("0x2a"), None, "decimal only");
    assert_eq!(parse_chaos_seed("-1"), None, "negative is not a seed");
    assert_eq!(
        parse_chaos_seed("18446744073709551616"),
        None,
        "overflow is not a seed"
    );
    assert_eq!(parse_chaos_seed("NaN"), None, "garbage is not a seed");
}

/// Default (no chaos seed): the interner hasher is zero-key SipHash-1-3 —
/// two hashers built from the same builder hash identically, and match
/// `std::hash::DefaultHasher::new()` exactly (the canonical fixed-key
/// form), so interning is deterministic across processes and machines
/// with the pinned toolchain (C6).
#[test]
fn interner_hasher_is_fixed_by_default() {
    let a = interner_build_hasher();
    let b = interner_build_hasher();
    let mut ha = a.build_hasher();
    ha.write(SAMPLE.as_bytes());
    let mut hb = b.build_hasher();
    hb.write(SAMPLE.as_bytes());
    assert_eq!(ha.finish(), hb.finish(), "same builder, same hash");

    let mut canonical = std::hash::DefaultHasher::new();
    canonical.write(SAMPLE.as_bytes());
    assert_eq!(
        ha.finish(),
        canonical.finish(),
        "default seed == zero-key DefaultHasher"
    );
}

/// Under chaos, the seed is the hasher's only knob: distinct seeds give
/// distinct hash streams for the same input (the mode actually exercises
/// seed-dependence instead of pretending to), and one seed is stable
/// across builders (the chaos runs stay comparable within a process).
#[test]
fn chaos_seed_changes_the_interner_hasher_deterministically() {
    let hash_under = |seed: u64| {
        let mut h = SeedBuildHasher::from_seed(seed).build_hasher();
        h.write(SAMPLE.as_bytes());
        h.finish()
    };
    assert_ne!(
        hash_under(7),
        hash_under(9),
        "distinct chaos seeds must hash differently"
    );
    assert_eq!(
        hash_under(7),
        hash_under(7),
        "one chaos seed is one deterministic hash stream"
    );
    assert_ne!(
        hash_under(7),
        {
            let mut h = interner_build_hasher().build_hasher();
            h.write(SAMPLE.as_bytes());
            h.finish()
        },
        "chaos differs from the zero-key default"
    );
}

/// The interner constructor is wired to the chaos-controlled hasher: two
/// `Interner::new()` instances resolve the same strings (the seed change
/// must not change observable interner semantics — `Spur` identity stays
/// insertion-ordered), and `Interner::with_seed` mints an explicit-seed
/// interner for the chaos CI harness without env-var mutation.
#[test]
fn interner_construction_is_seed_controlled() {
    let i1 = crate::interner::Interner::new();
    let i2 = crate::interner::Interner::new();
    let n1 = i1.intern("seed-controlled");
    assert_eq!(i2.resolve(i2.intern("seed-controlled")), "seed-controlled");
    assert_eq!(i1.resolve(n1), "seed-controlled");

    let seeded = crate::interner::Interner::with_seed(7);
    let name = seeded.intern("seed-controlled");
    assert_eq!(seeded.resolve(name), "seed-controlled");
}
