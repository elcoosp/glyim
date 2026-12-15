//! Synthetic-static minting: `SyntheticStaticAllocator` must produce IDs
//! in the reserved range that can never collide with user-allocated
//! def-map IDs, however many user items are allocated.

use super::test_utils::parse_and_build;
use crate::SyntheticStaticAllocator;
use glyim_core::def_id::{LocalDefId, SYNTHETIC_STATIC_BASE, StaticDefId};
use std::collections::HashSet;

#[test]
fn minting_is_monotonic_and_in_range() {
    let mut mint = SyntheticStaticAllocator::new();
    assert_eq!(mint.minted(), 0);
    assert_eq!(mint.remaining(), u32::MAX - SYNTHETIC_STATIC_BASE + 1);

    let mut prev_raw = None;
    for expected_index in 0..1_000u32 {
        let id = mint.mint_synthetic_static().unwrap();
        assert!(id.is_synthetic(), "minted id {id:?} must be synthetic");
        assert_eq!(id.synthetic_index(), Some(expected_index));
        assert_eq!(id.to_raw(), SYNTHETIC_STATIC_BASE + expected_index);
        if let Some(prev) = prev_raw {
            assert_eq!(id.to_raw(), prev + 1, "minting must be consecutive");
        }
        prev_raw = Some(id.to_raw());
    }
    assert_eq!(mint.minted(), 1_000);
    assert_eq!(
        mint.remaining(),
        u32::MAX - SYNTHETIC_STATIC_BASE + 1 - 1_000
    );
}

#[test]
fn minted_ids_disjoint_from_user_ids_after_heavy_allocation() {
    // Simulate the def-map's upward user counter well past the old
    // 9_000-item collision threshold of the pre-`SYNTHETIC_FN_BASE`
    // scheme, then mint synthetics and assert the sets are disjoint.
    let user_count: u32 = 2_000_000;
    let user_ids: HashSet<u32> = (0..user_count)
        .map(|raw| LocalDefId::from_usize(raw as usize).to_raw())
        .collect();

    let mut mint = SyntheticStaticAllocator::new();
    let mut synthetic_ids = HashSet::new();
    for _ in 0..100_000u32 {
        let id = mint.mint_synthetic_static().unwrap();
        assert!(id.is_synthetic());
        assert!(
            !user_ids.contains(&id.to_raw()),
            "synthetic id {id:?} collided with a user id"
        );
        assert!(synthetic_ids.insert(id.to_raw()), "duplicate mint {id:?}");
    }
}

#[test]
fn minted_ids_disjoint_from_real_def_map_user_ids() {
    // Same invariant against the real allocator: build a def map with
    // more top-level `static` items than the old 9_000 collision point,
    // then mint and assert no synthetic raw falls in the user range
    // `[0, max_local_def_id)`.
    let mut source = String::new();
    for i in 0..10_001 {
        use std::fmt::Write as _;
        let _ = writeln!(source, "static S{i}: u32 = 0;");
    }
    let (def_map, diags) = parse_and_build(&source);
    assert!(diags.is_empty(), "expected no diagnostics, got: {diags:?}");
    assert!(
        def_map.max_local_def_id > 9_000,
        "fixture must allocate >9_000 user ids, got {}",
        def_map.max_local_def_id
    );

    let mut mint = SyntheticStaticAllocator::new();
    for _ in 0..1_000u32 {
        let id = mint.mint_synthetic_static().unwrap();
        assert!(id.is_synthetic());
        assert!(
            (id.to_raw() as usize) >= def_map.max_local_def_id,
            "synthetic id {id:?} inside user range [0, {})",
            def_map.max_local_def_id
        );
        // The raw index also shares the space with `ConstDefId` aliases
        // in lowering, so it must not alias any user LocalDefId either.
        let as_local = LocalDefId::from_usize(id.index());
        assert!(as_local.index() >= def_map.max_local_def_id);
        assert!(!def_map.def_to_module.contains_key(&as_local));
    }
}

#[test]
fn exhaustion_is_a_hard_stop_not_a_wrap() {
    let mut mint = SyntheticStaticAllocator::new();
    let capacity = u32::MAX - SYNTHETIC_STATIC_BASE + 1;

    let mut last = None;
    for _ in 0..capacity {
        last = Some(mint.mint_synthetic_static().unwrap());
    }
    assert_eq!(last.unwrap().to_raw(), u32::MAX);
    assert_eq!(mint.remaining(), 0);
    assert_eq!(mint.minted(), capacity);

    // Exhausted: `None`, repeatedly, without panicking or wrapping into
    // the user range, and without consuming further indices.
    for _ in 0..3 {
        assert_eq!(mint.mint_synthetic_static(), None);
    }
    assert_eq!(mint.minted(), capacity);
    assert_eq!(mint.remaining(), 0);

    // Sanity: a fresh allocator is unaffected.
    let mut fresh = SyntheticStaticAllocator::new();
    assert_eq!(
        fresh.mint_synthetic_static(),
        StaticDefId::synthetic_from_index(0)
    );
}
