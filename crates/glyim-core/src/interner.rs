use lasso::Spur;
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
/// `Name`.
pub struct Name {
    symbol: Spur,
}

impl Name {
    /// `as_symbol`.
    #[must_use]
    pub fn as_symbol(self) -> Spur {
        self.symbol
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Name({})", self.symbol.into_inner())
    }
}

/// `Interner`.
///
/// CT-9 (plan §6 M3.9): the interner's internal map is keyed with
/// [`crate::chaos::SeedBuildHasher`] — zero-key SipHash-1-3 by default
/// (deterministic by construction, C6) and chaos-seeded under
/// `GLYIM_CHAOS=<n>`, replacing the per-instance random
/// `std::collections::hash_map::RandomState` (the one residual
/// randomisation source at this scope).
pub struct Interner {
    inner: Arc<lasso::ThreadedRodeo<lasso::Spur, crate::chaos::SeedBuildHasher>>,
}

impl Interner {
    /// new.
    ///
    /// The hasher is the process's chaos-controlled one
    /// ([`crate::chaos::interner_build_hasher`]); see the module docs for
    /// the default-vs-chaos contract.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(lasso::ThreadedRodeo::with_hasher(
                crate::chaos::interner_build_hasher(),
            )),
        }
    }

    /// An interner pinned to an explicit chaos seed, bypassing the
    /// environment. The chaos CI harness mints same-corpus interners
    /// under distinct seeds without `std::env` mutation; observable
    /// interner semantics are seed-independent by construction (`Spur`
    /// identity stays insertion-ordered).
    #[must_use]
    pub fn with_seed(seed: u64) -> Self {
        Self {
            inner: Arc::new(lasso::ThreadedRodeo::with_hasher(
                crate::chaos::SeedBuildHasher::from_seed(seed),
            )),
        }
    }

    #[inline]
    /// intern.
    #[must_use]
    pub fn intern(&self, s: &str) -> Name {
        Name {
            symbol: self.inner.get_or_intern(s),
        }
    }

    #[inline]
    /// resolve.
    #[must_use]
    pub fn resolve(&self, name: Name) -> &str {
        self.inner.resolve(&name.symbol)
    }

    /// lookup.
    #[must_use]
    pub fn lookup(&self, s: &str) -> Option<Name> {
        self.inner.get(s).map(|symbol| Name { symbol })
    }

    /// Number of interned symbols (M6: query-engine cache-sizing input — a
    /// salsa-backed `Database` sizes its interner-keyed query caches from
    /// this count rather than re-measuring the arena on every lookup).
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Whether no symbols have been interned yet (companion to [`len`](Self::len)).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

impl Clone for Interner {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl fmt::Debug for Interner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Interner").finish_non_exhaustive()
    }
}

impl Default for Interner {
    fn default() -> Self {
        Self::new()
    }
}
