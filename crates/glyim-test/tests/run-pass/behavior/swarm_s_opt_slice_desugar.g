// Slice-desugar pass coverage. This program is dense in exactly the MIR
// places the slice-desugar pass walks: `ConstantIndex` projections from
// slice-pattern prefixes/suffixes, `Subslice` for a `..rest` binding, and
// the `{ptr, len}` aggregates that range slicing lowers to. Indexing both
// an array and a slice, static range slices (full, middle, tail, empty),
// iteration, slices passed to helpers and the empty/full length edges all
// go through it. Every check uses distinct values, so a wrong pointer or
// length shifts the exit code.
//
// All checks must hold, then main returns 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: COMPILER-OPT-SLICE-DEGUGAR, TOOL-TEST-RUN-PASS
//@ backends: gam

// Walk a slice by index: exercises `Index` on a `&[i32]` plus `Len`.
fn sum_loop(s: &[i32]) -> i32 {
    let mut n = 0;
    let mut i: usize = 0;
    while i < s.len() {
        n = n + s[i];
        i = i + 1;
    }
    n
}

// Recursive `[x, ..rest]` pattern: exercises `ConstantIndex(0)` and the
// `Subslice`/`{ptr, len}` rebuild for `rest`.
fn sum_rest(s: &[i32]) -> i32 {
    match s {
        [] => 0,
        [x, ..rest] => x + sum_rest(rest),
    }
}

// Prefix and suffix at once: `ConstantIndex` from the front and from the
// end around a `..` middle.
fn ends(s: &[i32]) -> i32 {
    match s {
        [] => 0,
        [first, .., last] => first + last,
        _ => 0,
    }
}

fn main() -> i32 {
    let a = [10, 20, 30, 40];

    // Plain indexing of an array, both ends.
    if a[0] != 10 { return 1; }
    if a[3] != 40 { return 2; }

    // Range slicing with constant bounds, including full and empty edges.
    let all = &a[..];
    if all.len() != 4 { return 3; }
    let mid = &a[1..3];
    if mid.len() != 2 { return 4; }
    if mid[0] != 20 { return 5; }
    if mid[1] != 30 { return 6; }
    let tail = &a[2..];
    if tail.len() != 2 { return 7; }
    let empty = &a[..0];
    if empty.len() != 0 { return 8; }
    if !empty.is_empty() { return 9; }

    // Index a slice (not the array) and pass slices to helpers.
    if all[1] != 20 { return 10; }
    if sum_loop(all) != 100 { return 11; }
    if sum_loop(mid) != 50 { return 12; }
    if sum_rest(all) != 100 { return 13; }
    if sum_rest(tail) != 70 { return 14; }

    // Prefix/suffix slice patterns on full, tail and middle slices.
    if ends(all) != 50 { return 15; }
    if ends(tail) != 70 { return 16; }
    if ends(mid) != 50 { return 17; }

    // Iterating a slice (index-walk) visits every element once.
    let mut total = 0;
    for x in all {
        total = total + *x;
    }
    if total != 100 { return 18; }

    42
}
