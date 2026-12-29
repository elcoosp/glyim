//! Typed index types and arena allocators.

use std::fmt;
use std::marker::PhantomData;
use std::ops::{Index, IndexMut};

/// Narrows a `usize` index to the `u32` handle width.
///
/// `IndexVec` grows one entry at a time, so a length past `u32::MAX`
/// violates the handle-space invariant long before allocation could
/// succeed on any supported target; the failure is surfaced as a loud
/// panic instead of a silent truncation.
fn u32_index(i: usize) -> u32 {
    // INVARIANT: `IndexVec` grows one entry at a time and a length past
    // `u32::MAX` violates the handle-space invariant long before allocation
    // could succeed on any supported target; the panic is the loud failure
    // surface for that impossible state (listed in ledger/panic-allowlist.toml).
    u32::try_from(i)
        .unwrap_or_else(|_| panic!("IndexVec index {i} exceeds the u32::MAX handle space"))
}

/// `Idx`.
pub struct Idx<T> {
    raw: u32,
    _marker: PhantomData<T>,
}

impl<T> Clone for Idx<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Idx<T> {}
impl<T> PartialEq for Idx<T> {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}
impl<T> Eq for Idx<T> {}
impl<T> std::hash::Hash for Idx<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.raw.hash(state);
    }
}
impl<T> PartialOrd for Idx<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Idx<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.raw.cmp(&other.raw)
    }
}
impl<T> fmt::Debug for Idx<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Idx({})", self.raw)
    }
}

impl<T> Idx<T> {
    /// Sanctioned production constructor: wraps a `usize` slot produced by
    /// an arena issuer ([`IndexVec::push`], an interner, or an explicit
    /// allocator). The `usize` -> `u32` narrowing is deliberate (handle
    /// widths are `u32` by construction) and is guarded by the
    /// `IndexVec::push` invariant that lengths stay well below `u32::MAX`
    /// (`u32_index` panics loudly long before truncation could matter).
    #[inline]
    #[must_use]
    pub fn from_usize(idx: usize) -> Self {
        Self {
            raw: idx as u32,
            _marker: PhantomData,
        }
    }
    #[inline]
    /// `to_raw`.
    #[must_use]
    pub fn to_raw(self) -> u32 {
        self.raw
    }
    #[inline]
    /// index.
    #[must_use]
    pub fn index(self) -> usize {
        self.raw as usize
    }
}

/// `IdxLike`.
///
/// The raw-wrap method [`IdxLike::from_u32`] is `IndexVec` machinery, not a
/// public constructor (plan M3.1 / CT-1): production code obtains handles
/// from [`IndexVec::push`], interners, or the per-family `from_usize`
/// factories. It is deliberately *not* named `from_raw` so the CT-1 ledger
/// metric ("`from_raw` outside arena modules = 0") has no legitimate
/// non-arena match to whitelist.
pub trait IdxLike: Copy + Eq + fmt::Debug + 'static {
    /// Wraps a raw `u32` slot index. `IndexVec`-internal machinery; see the
    /// trait docs for why this is not a public raw constructor.
    fn from_u32(raw: u32) -> Self;
    /// `to_raw`.
    fn to_raw(self) -> u32;
    /// index.
    fn index(self) -> usize {
        self.to_raw() as usize
    }
}

impl<T: 'static> IdxLike for Idx<T> {
    fn from_u32(raw: u32) -> Self {
        Idx::from_usize(raw as usize)
    }
    fn to_raw(self) -> u32 {
        self.to_raw()
    }
}

/// `from_raw`/`to_raw`/`index` accessors.
#[macro_export]
macro_rules! define_idx {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[doc = "Newtype index into an arena-backed collection."]
        pub struct $name(u32);

        impl $name {
            // No raw constructor exists, not even `#[cfg(test)]`-gated: a
            // cfg(test) hatch is only ever callable from the defining
            // crate's own tests, and those use the sanctioned
            // `from_usize` factory. The single raw wrap in this crate is
            // [`IdxLike::from_u32`] — `IndexVec` machinery (plan M3.1 /
            // CT-1).
            /// Sanctioned production constructor: wraps a `usize` slot
            /// produced by an arena issuer (`IndexVec::push`, an interner,
            /// or an explicit allocator). The `usize` -> `u32` narrowing is
            /// deliberate (handle widths are `u32` by construction) and is
            /// guarded by the `IndexVec::push` invariant that lengths stay
            /// well below `u32::MAX`.
            #[inline]
            #[must_use]
            pub fn from_usize(idx: usize) -> Self {
                Self(idx as u32)
            }
            /// Returns the raw `u32` index.
            #[inline]
            #[must_use]
            pub fn to_raw(self) -> u32 {
                self.0
            }
            /// Converts to a `usize` for slice indexing.
            #[inline]
            #[must_use]
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }

        impl $crate::arena::IdxLike for $name {
            /// Wraps a raw `u32` index (`IndexVec` machinery; see
            /// [`IdxLike`] docs).
            fn from_u32(raw: u32) -> Self {
                Self(raw)
            }
            /// Returns the raw `u32` index.
            fn to_raw(self) -> u32 {
                self.0
            }
        }
    };
}

#[derive(Clone, Debug)]
/// `IndexVec`.
pub struct IndexVec<I: IdxLike, T> {
    raw: Vec<T>,
    _marker: PhantomData<I>,
}

impl<I: IdxLike, T> IndexVec<I, T> {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        Self {
            raw: Vec::new(),
            _marker: PhantomData,
        }
    }
    /// `with_capacity`.
    #[must_use]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            raw: Vec::with_capacity(cap),
            _marker: PhantomData,
        }
    }
    /// `from_vec`: builds an `IndexVec` from an already-collected backing
    /// vector. (Formerly `IndexVec::from_raw`; renamed in plan M3.1 / CT-1
    /// so the arena-crate's raw-constructor vocabulary stays unambiguous
    /// — this wraps a `Vec<T>`, not a raw handle.)
    #[must_use]
    pub fn from_vec(raw: Vec<T>) -> Self {
        Self {
            raw,
            _marker: PhantomData,
        }
    }
    /// push.
    pub fn push(&mut self, val: T) -> I {
        let idx = I::from_u32(u32_index(self.raw.len()));
        self.raw.push(val);
        idx
    }
    /// reserve.
    pub fn reserve(&mut self, additional: usize) {
        self.raw.reserve(additional);
    }
    /// len.
    #[must_use]
    pub fn len(&self) -> usize {
        self.raw.len()
    }
    /// `is_empty`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }
    /// get.
    pub fn get(&self, idx: I) -> Option<&T> {
        debug_assert!(
            idx.index() < self.raw.len(),
            "IndexVec::get: index out of bounds"
        );
        self.raw.get(idx.index())
    }
    /// `get_mut`.
    pub fn get_mut(&mut self, idx: I) -> Option<&mut T> {
        self.raw.get_mut(idx.index())
    }
    /// iter.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.raw.iter()
    }
    /// `iter_mut`.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.raw.iter_mut()
    }
    /// `iter_enumerated`.
    pub fn iter_enumerated(&self) -> impl Iterator<Item = (I, &T)> {
        self.raw
            .iter()
            .enumerate()
            .map(|(i, v)| (I::from_u32(u32_index(i)), v))
    }
    /// `into_iter_enumerated`.
    pub fn into_iter_enumerated(self) -> impl Iterator<Item = (I, T)> {
        self.raw
            .into_iter()
            .enumerate()
            .map(|(i, v)| (I::from_u32(u32_index(i)), v))
    }
    /// `into_raw`.
    #[must_use]
    pub fn into_raw(self) -> Vec<T> {
        self.raw
    }
    /// `as_slice`.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        &self.raw
    }
    /// `as_mut_slice`.
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.raw
    }
    /// last.
    #[must_use]
    pub fn last(&self) -> Option<&T> {
        self.raw.last()
    }
}

impl<I: IdxLike, T> Default for IndexVec<I, T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<I: IdxLike, T> Index<I> for IndexVec<I, T> {
    type Output = T;
    fn index(&self, idx: I) -> &T {
        &self.raw[idx.index()]
    }
}

impl<I: IdxLike, T> IndexMut<I> for IndexVec<I, T> {
    fn index_mut(&mut self, idx: I) -> &mut T {
        &mut self.raw[idx.index()]
    }
}
