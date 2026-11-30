//! CT-9 chaos/determinism mode (plan §6 M3.9, §5.2 CT-9).
//!
//! Constitution C6: *"Deterministic by construction. Same inputs ⇒
//! byte-identical outputs across thread counts, hash seeds, absolute
//! paths, machines. No `FxHashMap` iteration in compiler core."* The plan's
//! M3.9 DoD adds: *"…`GLYIM_CHAOS` mode implemented (no randomisation
//! sources yet beyond hash seeds)"*.
//!
//! The one randomisation source at this scope was the interner:
//! `lasso::ThreadedRodeo::new()` builds its internal map with
//! `std::collections::hash_map::RandomState` — SipHash-1-3 keyed with a
//! fresh random seed **per interner instance**, so interner-internal
//! bucket layout (and anything that ever iterates it) varies from process
//! to process. This module makes the seed controlled:
//!
//! - **Default (no `GLYIM_CHAOS`)**: zero-key SipHash-1-3
//!   (`std::hash::DefaultHasher`, seed `0`) — the canonical fixed-key
//!   form. Same algorithm and cost as today's `RandomState` (it is
//!   SipHash-1-3 too), but the seed is now a constant, so interning is
//!   deterministic by construction instead of determinstic by accident.
//! - **Chaos (`GLYIM_CHAOS=<seed>`)**: the seed is folded into every
//!   hasher the builder produces, so the interner's hash stream differs
//!   per seed while staying deterministic *within* one run. A CI gate can
//!   compile the same corpus under several seeds and require byte-equal
//!   outputs — proving output does not depend on the seed (the first
//!   measured step of RG-04), instead of relying on there being nothing
//!   seed-dependent left.
//!
//! The mode is parsed once per process (no clock, no randomness of its
//! own — the seed *is* the randomisation source, and it is an input), and
//! a malformed value is `None` rather than a silent success: the driver
//! reports it, it does not guess.

use std::hash::{BuildHasher, Hasher};
use std::sync::OnceLock;

/// The environment variable chaos mode reads its seed from.
pub const CHAOS_ENV: &str = "GLYIM_CHAOS";

/// Parse one `GLYIM_CHAOS` value: a decimal `u64` is a seed; anything
/// else (empty, whitespace, `0x…`, negative, overflow, garbage) is `None`
/// so a malformed value cannot silently disable the mode it was meant to
/// enable.
#[must_use]
pub fn parse_chaos_seed(value: &str) -> Option<u64> {
    value.parse::<u64>().ok()
}

/// The process's chaos seed, read from `GLYIM_CHAOS` once (cached; the
/// environment is process-wide, so the answer must not drift mid-run).
///
/// The env read itself is the only untested branch — it is std glue over
/// [`parse_chaos_seed`], which carries the tests.
#[must_use]
pub fn chaos_seed() -> Option<u64> {
    static SEED: OnceLock<Option<u64>> = OnceLock::new();
    *SEED.get_or_init(|| {
        std::env::var(CHAOS_ENV)
            .ok()
            .and_then(|v| parse_chaos_seed(&v))
    })
}

/// A SipHash-1-3 builder with an explicit seed (constitution C6: hash
/// seeds are inputs, not entropy).
///
/// - `seed == 0` builds plain `std::hash::DefaultHasher`s — the zero-key
///   canonical form, bit-identical across builders, processes and
///   machines on the pinned toolchain.
/// - `seed != 0` folds the seed into the first write of every hasher it
///   builds, so each seed is one distinct deterministic hash stream.
///
/// `Copy`, `Send` and `Sync`: the interner shares it across threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SeedBuildHasher {
    seed: u64,
}

impl SeedBuildHasher {
    /// The deterministic default: zero-key SipHash-1-3.
    pub const DEFAULT: Self = Self { seed: 0 };

    /// A builder whose hash stream is derived from `seed`.
    #[must_use]
    pub const fn from_seed(seed: u64) -> Self {
        Self { seed }
    }

    /// The builder the process's interner should be built with: the
    /// chaos seed when `GLYIM_CHAOS` is set, the zero-key default
    /// otherwise.
    #[must_use]
    pub fn for_interner() -> Self {
        match chaos_seed() {
            Some(seed) => Self::from_seed(seed),
            None => Self::DEFAULT,
        }
    }
}

impl BuildHasher for SeedBuildHasher {
    type Hasher = std::hash::DefaultHasher;

    fn build_hasher(&self) -> Self::Hasher {
        let mut hasher = std::hash::DefaultHasher::new();
        if self.seed != 0 {
            hasher.write_u64(self.seed);
        }
        hasher
    }
}

/// The interner's build-hasher for this process (CT-9: the single
/// residual randomisation source, now seed-controlled). See
/// [`SeedBuildHasher::for_interner`].
#[must_use]
pub fn interner_build_hasher() -> SeedBuildHasher {
    SeedBuildHasher::for_interner()
}
