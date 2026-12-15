use crate::arena::IdxLike;
use std::fmt;

macro_rules! define_def_id {
    ($($(#[$meta:meta])* $name:ident),* $(,)?) => {
        $(
            #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
            $(#[$meta])*
            pub struct $name(u32);

            impl $name {
                // No raw constructor exists, not even `#[cfg(test)]`-gated
                // (see `arena::define_idx!`); [`IdxLike::from_u32`] —
                // `IndexVec` machinery — is the only raw wrap in this
                // crate (plan M3.1 / CT-1).
                /// Sanctioned production constructor: wraps a `usize` slot
                /// produced by an arena issuer (`IndexVec::push`, an
                /// interner, or an explicit allocator). The `usize` ->
                /// `u32` narrowing is deliberate (handle widths are `u32`
                /// by construction) and is guarded by the `IndexVec::push`
                /// invariant that lengths stay well below `u32::MAX`.
                #[inline]
                #[must_use]
                pub fn from_usize(idx: usize) -> Self { Self(idx as u32) }
                /// The raw `u32` backing this ID, for interning tables that
                /// key on the plain integer.
                pub fn to_raw(self) -> u32 { self.0 }
                /// The ID as a `usize` index, for `IndexVec`-style indexing.
                pub fn index(self) -> usize { self.0 as usize }
            }

            impl IdxLike for $name {
                /// Wraps a raw `u32` index (`IndexVec` machinery; see
                /// [`IdxLike`] docs).
                fn from_u32(raw: u32) -> Self { Self(raw) }
                fn to_raw(self) -> u32 { self.0 }
            }
        )*
    };
}

define_def_id!(
    /// The interning ID of a crate in the compiler session's crate table.
    CrateId,
    /// The def-map-local ID of a definition within one crate.
    LocalDefId,
);

/// A globally unique definition reference: which crate, which local def.
///
/// `DefId`s survive across crates because the `krate` half namespaces the
/// crate-local [`LocalDefId`]; within one compilation session the crate
/// table is stable, so the pair is a valid long-lived key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefId {
    /// The crate the definition belongs to.
    pub krate: CrateId,
    /// The definition's ID within that crate's def map.
    pub local_id: LocalDefId,
}

impl DefId {
    /// Pairs a crate with its crate-local definition ID into a global one.
    #[must_use]
    pub fn new(krate: CrateId, local_id: LocalDefId) -> Self {
        Self { krate, local_id }
    }
}

impl fmt::Display for CrateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "crate[{}]", self.0)
    }
}
impl fmt::Display for DefId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}", self.krate, self.local_id.0)
    }
}

define_def_id!(
    /// The ID of an ADT (struct or enum) definition.
    AdtId,
    /// The ID of a function definition (free function or method).
    FnDefId,
    /// The ID of a closure definition.
    ClosureId,
    /// The ID of a trait definition.
    TraitDefId,
    /// The ID of an impl block.
    ImplDefId,
    /// The ID of an opaque type (`impl Trait`) definition.
    OpaqueTyId,
    /// The ID of a type alias definition.
    TypeAliasId,
    /// The ID of a `const` item definition.
    ConstDefId,
    /// The ID of a `static` item definition.
    StaticDefId,
    /// The index of one enum variant within its ADT.
    VariantIdx
);

/// Base of the reserved synthetic-builtin `FnDefId` range.
///
/// Compiler-synthesized builtin methods (primitive methods, `Vec::push`,
/// `Option::unwrap`, …) have no user definition and no MIR body; typeck
/// allocates their `FnDefId`s downward from `u32::MAX` (see
/// `TyCtxMut::next_builtin_fn_id` in glyim-type). User `FnDefId`s are
/// def-map-local indices allocated upward from 0, so the ranges only
/// meet after ~4 billion user functions. The previous scheme allocated
/// builtins *upward from 9000 in the same space*, so the 9000th user
/// definition collided with the first builtin (`FnDef9000` type
/// mismatches on programs with ≥9000 top-level items) — and every
/// downstream `>= 9_000` guard misclassified large user programs.
/// One shared predicate keeps the three former guard sites agreeing.
pub const SYNTHETIC_FN_BASE: u32 = u32::MAX - 1_000_000;

impl FnDefId {
    /// Whether this ID was compiler-allocated for a synthetic builtin
    /// method (no HIR/MIR body; lowered as an intrinsic or a sentinel).
    #[must_use]
    pub const fn is_synthetic_builtin(self) -> bool {
        self.0 >= SYNTHETIC_FN_BASE
    }
}

/// Base of the reserved synthetic `StaticDefId` range.
///
/// Compiler-minted statics with no user definition (GSX blueprint statics
/// minted in `glyim-lower::gsx_blueprint`) allocate their `StaticDefId`s
/// upward from this base (see `SyntheticStaticAllocator` in glyim-def-map,
/// the static analogue of `TyCtxMut::next_builtin_fn_id` in glyim-type).
/// User `StaticDefId`s are def-map-local indices (the `LocalDefId`s of
/// `static` items, allocated upward from 0 by `build_def_map` and
/// re-seeded above `max_local_def_id` by typeck), so the ranges only meet
/// after ~4 billion user items — the same practical invariant as
/// [`SYNTHETIC_FN_BASE`], plus a hard mint-side stop: the allocator
/// returns `None` rather than minting past `u32::MAX`, and `build_def_map`
/// diagnoses a user counter that ever reaches this base.
pub const SYNTHETIC_STATIC_BASE: u32 = u32::MAX - 1_000_000;

impl StaticDefId {
    /// Whether this ID was compiler-minted for a synthetic static (no user
    /// `static` item; e.g. a GSX blueprint static).
    #[must_use]
    pub const fn is_synthetic(self) -> bool {
        self.0 >= SYNTHETIC_STATIC_BASE
    }

    /// The synthetic static at `index` within the reserved range
    /// (`SYNTHETIC_STATIC_BASE + index`), or `None` when `index` runs past
    /// the top of the `u32` space (range exhaustion).
    #[must_use]
    pub const fn synthetic_from_index(index: u32) -> Option<Self> {
        match SYNTHETIC_STATIC_BASE.checked_add(index) {
            Some(raw) => Some(Self(raw)),
            None => None,
        }
    }

    /// This ID's index within the reserved synthetic range, or `None` for
    /// a user-allocated ID. Inverse of [`Self::synthetic_from_index`].
    #[must_use]
    pub const fn synthetic_index(self) -> Option<u32> {
        if self.is_synthetic() {
            Some(self.0 - SYNTHETIC_STATIC_BASE)
        } else {
            None
        }
    }
}
