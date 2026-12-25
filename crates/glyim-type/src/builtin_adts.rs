//! Single source of truth for every ADT that the compiler pre-registers at
//! a fixed, reserved `AdtId` before processing user source.
//!
//! AdtIds in the range `1000..2000` are **reserved for builtins** and are
//! disjoint from user-declared `LocalDefId`s (which start at 0). The
//! `register_builtin_ranges` function in `ty_ctx_mut.rs` must register every
//! variant of this enum using `BuiltinAdt::X.adt_id()`, and any code that
//! needs to canonicalize a user-declared alias of a builtin name to its
//! reserved id must go through `BuiltinAdt::from_name(...).adt_id()`.
//!
//! Adding a new builtin requires adding a variant here — nothing else.
//! The compiler will refuse to build if a match on `BuiltinAdt` is not
//! exhaustive, so no variant can be silently forgotten.

/// Every ADT pre-registered by `register_builtin_ranges`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinAdt {
    // Range types — the compiler treats these specially (slicing, `for`,
    // range patterns all lower through `lang_items::Range*`).
    /// `Range`.
    Range,
    /// `RangeInclusive`.
    RangeInclusive,
    /// `RangeFrom`.
    RangeFrom,
    /// `RangeTo`.
    RangeTo,
    /// `RangeToInclusive`.
    RangeToInclusive,

    // Interior mutability — the borrow checker consults `Cell`/`RefCell`/
    // `UnsafeCell` to relax aliasing rules.
    /// `UnsafeCell`.
    UnsafeCell,

    // Fundamental library types that the standard library ALSO declares in
    // `.g` source. User-declared `enum Option<T>` must resolve to the same
    // `AdtId` as the builtin placeholder, or the same logical type splits
    // into two incompatible AdtIds.
    /// `Option`.
    Option,
    /// `Result`.
    Result,
    /// `Ordering`.
    Ordering,
    /// `ExitStatus`.
    ExitStatus,
    /// `Vec`.
    Vec,
    /// `PhantomData`.
    PhantomData,
    /// `Box`.
    Box,
    /// `String`.
    String,
    // io.g types declared by name in the assembled stdlib. Canonicalizing
    // them through `BuiltinAdt` gives `adt_id_for_item`,
    // `resolve_name_to_adt_ty`, and the module walker a single,
    // order-independent answer. Ids 1070..1073 are disjoint from every other
    // reservation (1000..1050 builtin ADTs, 1060/1061 slice/str synthetic
    // ids, 2001+ trait ids, 0x4000_0000+ impl-method ids).
    /// `Error`.
    Error,
    /// `ErrorKind`.
    ErrorKind,
    /// `BufReader`.
    BufReader,
    /// `BufWriter`.
    BufWriter,
    // sync.g atomics: the stdlib re-declares these structs, but their methods
    // (load/store/fetch_*/compare_exchange) are the builtin table keyed on
    // these reserved ids, so the stdlib names must canonicalize to them.
    /// `AtomicBool`.
    AtomicBool,
    /// `AtomicUsize`.
    AtomicUsize,
    /// `AtomicU8`.
    AtomicU8,
    /// `AtomicI32`.
    AtomicI32,
    /// `AtomicU32`.
    AtomicU32,
}

impl BuiltinAdt {
    /// Every variant, for use by `register_builtin_ranges`'s iteration.
    pub const ALL: &'static [Self] = &[
        Self::Range,
        Self::RangeInclusive,
        Self::RangeFrom,
        Self::RangeTo,
        Self::RangeToInclusive,
        Self::UnsafeCell,
        Self::Option,
        Self::Result,
        Self::Ordering,
        Self::ExitStatus,
        Self::Vec,
        Self::PhantomData,
        Self::Box,
        Self::String,
        Self::Error,
        Self::ErrorKind,
        Self::BufReader,
        Self::BufWriter,
        Self::AtomicBool,
        Self::AtomicUsize,
        Self::AtomicU8,
        Self::AtomicI32,
        Self::AtomicU32,
    ];

    /// The reserved `AdtId` (as a raw u32) for this builtin.
    #[must_use]
    pub fn adt_id(self) -> u32 {
        match self {
            Self::Range => 1000,
            Self::RangeInclusive => 1001,
            Self::RangeFrom => 1002,
            Self::RangeTo => 1003,
            Self::RangeToInclusive => 1004,
            Self::UnsafeCell => 1005,
            Self::Option => 1010,
            Self::Result => 1011,
            Self::Ordering => 1015,
            Self::Vec => 1020,
            Self::ExitStatus => 1022,
            Self::PhantomData => 1030,
            Self::Box => 1040,
            Self::String => 1050,
            Self::Error => 1070,
            Self::ErrorKind => 1071,
            Self::BufReader => 1072,
            Self::BufWriter => 1073,
            Self::AtomicBool => 1016,
            Self::AtomicUsize => 1017,
            Self::AtomicU8 => 1018,
            Self::AtomicI32 => 1019,
            Self::AtomicU32 => 1021,
        }
    }

    /// The source-level name this builtin is registered under. Must match
    /// the identifier a `.g` source uses when it re-declares the type.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Range => "Range",
            Self::RangeInclusive => "RangeInclusive",
            Self::RangeFrom => "RangeFrom",
            Self::RangeTo => "RangeTo",
            Self::RangeToInclusive => "RangeToInclusive",
            Self::UnsafeCell => "UnsafeCell",
            Self::Option => "Option",
            Self::Result => "Result",
            Self::Ordering => "Ordering",
            Self::ExitStatus => "ExitStatus",
            Self::Vec => "Vec",
            Self::PhantomData => "PhantomData",
            Self::Box => "Box",
            Self::String => "String",
            Self::Error => "Error",
            Self::ErrorKind => "ErrorKind",
            Self::BufReader => "BufReader",
            Self::BufWriter => "BufWriter",
            Self::AtomicBool => "AtomicBool",
            Self::AtomicUsize => "AtomicUsize",
            Self::AtomicU8 => "AtomicU8",
            Self::AtomicI32 => "AtomicI32",
            Self::AtomicU32 => "AtomicU32",
        }
    }

    /// Look up a variant by its source-level name.
    ///
    /// `Err(name)` — nothing in `BuiltinAdt` has that name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|b| b.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustc_hash::FxHashSet;

    #[test]
    fn all_ids_are_unique_and_in_reserved_range() {
        let mut seen = FxHashSet::default();
        for b in BuiltinAdt::ALL {
            let id = b.adt_id();
            assert!(
                (1000..2000).contains(&id),
                "{} has AdtId {id} outside the reserved 1000..2000 range",
                b.name(),
            );
            assert!(seen.insert(id), "duplicate AdtId {id} (from {})", b.name());
        }
    }

    #[test]
    fn all_names_are_unique_and_round_trip() {
        let mut seen = FxHashSet::default();
        for b in BuiltinAdt::ALL {
            let n = b.name();
            assert!(seen.insert(n), "duplicate name {n}");
            assert_eq!(
                BuiltinAdt::from_name(n),
                Some(*b),
                "round-trip failed for {n}"
            );
        }
        assert_eq!(BuiltinAdt::from_name("NotAThing"), None);
    }
}
