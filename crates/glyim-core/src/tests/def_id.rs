use crate::def_id::{AdtId, CrateId, DefId, LocalDefId, SYNTHETIC_STATIC_BASE, StaticDefId};

#[test]
fn crate_id_roundtrip() {
    let raw = 42u32;
    let id = CrateId::from_usize(raw as usize);
    assert_eq!(id.to_raw(), raw);
    assert_eq!(id.index(), raw as usize);
    assert_eq!(format!("{id}"), "crate[42]");
}

#[test]
fn local_def_id_roundtrip() {
    let raw = 99u32;
    let id = LocalDefId::from_usize(raw as usize);
    assert_eq!(id.to_raw(), raw);
    assert_eq!(id.index(), raw as usize);
}

#[test]
fn def_id_new_display() {
    let krate = CrateId::from_usize(1);
    let local = LocalDefId::from_usize(2);
    let def = DefId::new(krate, local);
    assert_eq!(def.krate, krate);
    assert_eq!(def.local_id, local);
    assert_eq!(format!("{def}"), "crate[1]::2");
}

#[test]
fn synthetic_static_round_trip() {
    // Every index in the reserved range round-trips, endpoints included.
    let capacity = u32::MAX - SYNTHETIC_STATIC_BASE + 1;
    for index in [0, 1, 999_999, capacity - 1] {
        let id = StaticDefId::synthetic_from_index(index).unwrap();
        assert_eq!(id.to_raw(), SYNTHETIC_STATIC_BASE + index);
        assert!(id.is_synthetic());
        assert_eq!(id.synthetic_index(), Some(index));
    }
    // One past the last in-range index (and the far extreme) is exhaustion.
    assert_eq!(StaticDefId::synthetic_from_index(capacity), None);
    assert_eq!(StaticDefId::synthetic_from_index(u32::MAX), None);
}

#[test]
fn synthetic_static_predicate_boundaries() {
    // The base itself and the top of the space are synthetic; the id just
    // below the base, 0, and a "large" user id are not (9_000 echoes the
    // old upward-from-9000 FnDefId collision the fn precedent fixed).
    assert!(StaticDefId::from_usize(SYNTHETIC_STATIC_BASE as usize).is_synthetic());
    assert!(StaticDefId::from_usize(u32::MAX as usize).is_synthetic());
    assert!(!StaticDefId::from_usize(SYNTHETIC_STATIC_BASE as usize - 1).is_synthetic());
    assert!(!StaticDefId::from_usize(0).is_synthetic());
    assert!(!StaticDefId::from_usize(9_000).is_synthetic());
    assert_eq!(
        StaticDefId::from_usize(SYNTHETIC_STATIC_BASE as usize - 1).synthetic_index(),
        None
    );
    assert_eq!(StaticDefId::from_usize(0).synthetic_index(), None);
}

#[test]
fn user_static_ids_never_synthetic_after_heavy_allocation() {
    // User ids are def-map indices allocated upward from 0. Allocate far
    // more than the synthetic range's size and assert none of them enters
    // the reserved range (the disjointness invariant `is_synthetic`
    // consumers rely on).
    let capacity = u32::MAX - SYNTHETIC_STATIC_BASE + 1;
    for raw in 0..(2 * capacity) {
        let user = LocalDefId::from_usize(raw as usize);
        let static_id = StaticDefId::from_usize(user.index());
        assert!(
            !static_id.is_synthetic(),
            "user id {raw} collided with the synthetic range"
        );
        assert_eq!(static_id.synthetic_index(), None);
    }
}

#[test]
fn other_def_ids() {
    let adt = AdtId::from_usize(10);
    assert_eq!(adt.to_raw(), 10);
    assert_eq!(adt.index(), 10);
}
