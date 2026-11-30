use crate::const_val::Const;
use crate::region::Region;
use crate::ty::Ty;
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
/// `Substitution`.
pub struct Substitution {
    index: u32,
    len: u16,
}

impl Substitution {
    /// Crate-internal constructor pairing a substitution slot index with
    /// its length. (Formerly `Substitution::from_raw`; the CT-1
    /// private-constructor ratchet (plan M3.1) reserves the `from_raw`
    /// name for the `#[cfg(test)]`-only arena escape hatches, so this
    /// two-part constructor carries a name of its own.)
    pub(crate) fn from_parts(index: u32, len: u16) -> Self {
        Self { index, len }
    }

    /// Create an empty substitution with no generic arguments.
    #[must_use]
    pub fn empty() -> Self {
        Self { index: 0, len: 0 }
    }
    /// index.
    #[must_use]
    pub fn index(self) -> u32 {
        self.index
    }
    /// len.
    #[must_use]
    pub fn len(self) -> u16 {
        self.len
    }
    /// `is_empty`.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }
}

impl fmt::Debug for Substitution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Substitution(index={}, len={})", self.index, self.len)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
/// `GenericArg`.
pub enum GenericArg {
    /// `Ty`.
    Ty(Ty),
    /// `Lifetime`.
    Lifetime(Region),
    /// Const item.
    Const(Const),
}
