//! The brute-force layout reference core (plan §6 M4.11 / §5.3 CO-10).
//!
//! The "slow-but-obviously-correct" layout third of M4.11: from a plain
//! field `(size, align)` table, derive the minimal valid aggregate layout
//! by *search*, not by the production arithmetic. Nothing here shares code
//! with [`crate::SimpleLayoutComputer`] — the candidate sizes are scanned
//! upward and candidate offset assignments enumerated — so agreement
//! between the two faces is a semantic signal, not a tautology.
//!
//! Faces:
//! - [`brute_force_min_size`]: exhaustive DFS over offset assignments
//!   (largest-align-first with pruning), minimal size multiple of the
//!   type align that fits every field aligned and disjoint.
//! - [`brute_force_min_offsets`]: the minimal *sequential* placement in
//!   declaration order — what a fixed-order compiler must produce if its
//!   layout is optimal.
//! - [`brute_force_direct_tag_min_size`]: upward size scan for a
//!   direct-tag enum (tag bytes, then each variant payload aligned after
//!   it; variants may overlap each other but never the tag).
//! - [`brute_force_array_stride`]: upward stride scan (minimal multiple
//!   of the element align that fits the element).
//! - [`validate_aggregate_layout`]: the invariants the searches are built
//!   from, checkable against any production layout.

/// Round `value` up to the next multiple of `multiple` (`multiple >= 1`).
fn align_up(value: u64, multiple: u64) -> u64 {
    if multiple <= 1 {
        return value;
    }
    let rem = value % multiple;
    if rem == 0 {
        value
    } else {
        value + (multiple - rem)
    }
}

/// Exhaustive search for the minimal valid container size for `fields`:
/// every field placed at an aligned, pairwise-disjoint offset within
/// `[0, S)`, with `S` a multiple of the maximum field align. Offsets are
/// enumerated largest-align-first (a search order, not a layout claim —
/// the result is order-independent).
///
/// This is the **reorderable lower bound**: it may place fields in any
/// order, so a sequential (declaration-order) layout can legitimately
/// exceed it whenever a different field order would pack tighter — that
/// gap is exactly the field-reordering optimization the plan schedules
/// as PF-22 (§4.4, M11.2), not a layout bug. The exact production
/// contract for the current sequential layout is
/// [`brute_force_min_size_sequential`].
pub fn brute_force_min_size(fields: &[(u64, u64)]) -> u64 {
    let max_align = fields.iter().map(|(_, a)| *a).max().unwrap_or(1);
    let mut order: Vec<usize> = (0..fields.len()).collect();
    order.sort_by(|&i, &j| {
        fields[j]
            .1
            .cmp(&fields[i].1)
            .then(fields[j].0.cmp(&fields[i].0))
    });
    let mut occupied: Vec<(u64, u64)> = Vec::new();
    let mut best = u64::MAX;
    search(fields, &order, 0, max_align, &mut occupied, &mut best);
    best
}

/// DFS worker: place `order[pos]` at every aligned, non-overlapping
/// offset, recurse; at the leaf, the candidate size is the align-rounded
/// maximal field end. Prunes any branch whose current end already meets
/// or exceeds the best-known size.
fn search(
    fields: &[(u64, u64)],
    order: &[usize],
    pos: usize,
    max_align: u64,
    occupied: &mut Vec<(u64, u64)>,
    best: &mut u64,
) {
    if pos == order.len() {
        let max_end = occupied.iter().map(|(o, s)| o + s).max().unwrap_or(0);
        let candidate = align_up(max_end, max_align);
        if candidate < *best {
            *best = candidate;
        }
        return;
    }
    let (size, align) = fields[order[pos]];
    // A placement beyond the best known rounded size cannot improve it.
    let limit = if *best == u64::MAX {
        // Unpruned bound: every field back-to-back with worst-case padding.
        fields.iter().map(|(s, _)| *s).sum::<u64>() + max_align * fields.len() as u64
    } else {
        *best
    };
    let mut offset = 0u64;
    while offset + size <= limit {
        let fits = occupied
            .iter()
            .all(|(o, s)| offset + size <= *o || *o + *s <= offset);
        if fits {
            occupied.push((offset, size));
            search(fields, order, pos + 1, max_align, occupied, best);
            occupied.pop();
        }
        offset += align;
    }
}

/// The minimal *sequential* placement in declaration order: each field at
/// the first aligned offset at or after the previous field's end, the
/// container rounded to the maximum align. For a fixed-order layout this
/// is provably the minimal size — so production offsets must equal it.
pub fn brute_force_min_offsets(fields: &[(u64, u64)]) -> Vec<u64> {
    let mut offsets = Vec::with_capacity(fields.len());
    let mut cursor = 0u64;
    for (size, align) in fields {
        let start = align_up(cursor, *align);
        offsets.push(start);
        cursor = start + size;
    }
    offsets
}

/// The exact fixed-order contract: the minimal valid size for the
/// declaration-order sequential placement (the greedy end, align-rounded).
/// Production — which lays fields out in declaration order today — must
/// match this exactly; a mismatch is a layout bug.
pub fn brute_force_min_size_sequential(fields: &[(u64, u64)]) -> u64 {
    let max_align = fields.iter().map(|(_, a)| *a).max().unwrap_or(1);
    let end = fields.iter().fold(0u64, |cursor, (size, align)| {
        align_up(cursor, *align) + size
    });
    align_up(end, max_align)
}

/// Upward size scan for a direct-tag enum: the tag occupies
/// `[0, tag_size)`; each variant payload must find an aligned offset at
/// or after the tag within `[0, S)`; `S` is a multiple of the overall
/// align (tag align vs variant aligns). Variants overlap each other (they
/// are alternatives) but never the tag.
pub fn brute_force_direct_tag_min_size(tag_size: u64, variants: &[(u64, u64)]) -> u64 {
    let max_align = variants
        .iter()
        .map(|(_, a)| *a)
        .chain(std::iter::once(tag_size.max(1)))
        .max()
        .unwrap_or(1);
    let bound = tag_size + variants.iter().map(|(s, _)| *s).sum::<u64>() + max_align;
    let mut candidate = align_up(tag_size.max(1), max_align);
    while candidate <= bound {
        let fits = variants.iter().all(|(size, align)| {
            let start = align_up(tag_size, *align);
            start + size <= candidate
        });
        if fits {
            return candidate;
        }
        candidate += max_align;
    }
    bound
}

/// Upward stride scan: the minimal stride that both fits the element and
/// is a multiple of the element's align.
pub fn brute_force_array_stride(elem_size: u64, elem_align: u64) -> u64 {
    let mut stride = elem_size.max(1);
    while !stride.is_multiple_of(elem_align) {
        stride += 1;
    }
    stride
}

/// The validity invariants every aggregate layout must satisfy (the same
/// facts the brute-force searches are built from), checked against a
/// production layout: aligned offsets, in-bounds non-overlapping fields,
/// the size a multiple of the align, the align the field maximum.
pub fn validate_aggregate_layout(
    size: u64,
    align: u64,
    fields: &[(u64, u64)],
    offsets: &[u64],
    is_union: bool,
) -> Result<(), String> {
    if offsets.len() != fields.len() {
        return Err(format!(
            "offset count {} != field count {}",
            offsets.len(),
            fields.len()
        ));
    }
    let max_field_align = fields.iter().map(|(_, a)| *a).max().unwrap_or(1);
    if align != max_field_align {
        return Err(format!(
            "align {align} != max field align {max_field_align}"
        ));
    }
    if !size.is_multiple_of(align) {
        return Err(format!("size {size} not a multiple of align {align}"));
    }
    if is_union {
        // Union members all start at 0 and overlap by design; the container
        // must fit the largest member.
        let max_member = fields.iter().map(|(s, _)| *s).max().unwrap_or(0);
        if size < max_member {
            return Err(format!(
                "union size {size} smaller than member {max_member}"
            ));
        }
        if offsets.iter().any(|o| *o != 0) {
            return Err("union member not at offset 0".to_string());
        }
        return Ok(());
    }
    for (i, ((fsize, falign), off)) in fields.iter().zip(offsets).enumerate() {
        if off % falign != 0 {
            return Err(format!("field {i} offset {off} not aligned to {falign}"));
        }
        if off + fsize > size {
            return Err(format!(
                "field {i} [{off}, {}) exceeds size {size}",
                off + fsize
            ));
        }
        for (j, ((osize, _), ooff)) in fields.iter().zip(offsets).enumerate() {
            if j > i {
                let disjoint = off + fsize <= *ooff || *ooff + *osize <= *off;
                if !disjoint {
                    return Err(format!("fields {i} and {j} overlap"));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod sanity {
    use super::*;

    #[test]
    fn align_up_basics() {
        assert_eq!(align_up(0, 4), 0);
        assert_eq!(align_up(1, 4), 4);
        assert_eq!(align_up(4, 4), 4);
        assert_eq!(align_up(9, 8), 16);
        assert_eq!(align_up(7, 1), 7);
    }
}
