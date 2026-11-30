//! Brute-force layout oracle bench (plan §6 M4.11 / §5.3 CO-10).
//!
//! Dependency-free (`harness = false`), mirroring the `reference_oracle`
//! bench: pins the cost of one brute-force pass over a fixed corpus of
//! field tables — the exhaustive minimal-size DFS (reorderable lower
//! bound), the sequential minimum/offsets, the direct-tag scan and the
//! validity checker. The oracle is search-based by design, so the pinned
//! budget is a *watch*, not a gate: a sudden jump means the corpus grew
//! or the search lost its pruning.
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-layout --bench brute_force_layout
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_layout::brute_force::{
    brute_force_array_stride, brute_force_direct_tag_min_size, brute_force_min_offsets,
    brute_force_min_size, brute_force_min_size_sequential, validate_aggregate_layout,
};

/// The corpus: field tables spanning gap-free, gappy, packed-tail and
/// wide-mixed shapes, plus the direct-tag and array faces.
fn corpus() -> Vec<(String, Vec<(u64, u64)>)> {
    vec![
        ("u8_i32".to_string(), vec![(1, 1), (4, 4)]),
        ("i32_u8_u16".to_string(), vec![(4, 4), (1, 1), (2, 2)]),
        (
            "u16_u8_u8_u32".to_string(),
            vec![(2, 2), (1, 1), (1, 1), (4, 4)],
        ),
        ("u64_u8_u8".to_string(), vec![(8, 8), (1, 1), (1, 1)]),
        ("i32_u8_u64".to_string(), vec![(4, 4), (1, 1), (8, 8)]),
        ("u8x4".to_string(), vec![(1, 1), (1, 1), (1, 1), (1, 1)]),
        ("u64x3".to_string(), vec![(8, 8), (8, 8), (8, 8)]),
    ]
}

fn main() {
    let corpus = corpus();

    let start = Instant::now();
    let mut lower_bounds = Vec::new();
    for (_, fields) in &corpus {
        lower_bounds.push(brute_force_min_size(fields));
    }
    let dfs = start.elapsed();

    let start = Instant::now();
    let mut sequential = Vec::new();
    for (_, fields) in &corpus {
        sequential.push(brute_force_min_size_sequential(fields));
    }
    let seq = start.elapsed();

    let start = Instant::now();
    let mut offsets_total = 0usize;
    for (_, fields) in &corpus {
        offsets_total += brute_force_min_offsets(fields).len();
    }
    let offsets = start.elapsed();

    let start = Instant::now();
    let direct_tag = brute_force_direct_tag_min_size(1, &[(0, 1), (4, 4)]);
    let tag = start.elapsed();

    let start = Instant::now();
    let stride = brute_force_array_stride(4, 4);
    let arr = start.elapsed();

    let start = Instant::now();
    let mut valid = 0usize;
    for (_, fields) in &corpus {
        let offsets = brute_force_min_offsets(fields);
        let size = brute_force_min_size_sequential(fields);
        let align = fields.iter().map(|(_, a)| *a).max().unwrap_or(1);
        if validate_aggregate_layout(size, align, fields, &offsets, false).is_ok() {
            valid += 1;
        }
    }
    let validate = start.elapsed();

    println!("brute-force layout oracle bench (plan M4.11 / CO-10)");
    for (i, (name, fields)) in corpus.iter().enumerate() {
        println!(
            "  {name:16} lower={:3} sequential={:3} fields={}",
            lower_bounds[i],
            sequential[i],
            fields.len()
        );
    }
    println!("  exhaustive DFS (7 tables):   {dfs:?}");
    println!("  sequential minimum:          {seq:?}");
    println!("  sequential offsets:          {offsets:?} ({offsets_total} fields)");
    println!("  direct-tag scan (u8+i32):    {tag:?} -> {direct_tag} bytes");
    println!("  array stride scan (i32):     {arr:?} -> {stride} bytes");
    println!(
        "  validity sweep:              {validate:?} ({valid}/{} valid)",
        corpus.len()
    );
    black_box((dfs, seq, offsets, tag, arr, validate));
}
