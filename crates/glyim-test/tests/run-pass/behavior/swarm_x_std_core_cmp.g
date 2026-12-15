// Comparison traits and free functions from cmp.g: i32 now implements
// PartialEq/Eq/PartialOrd/Ord, so the generic `cmp::max`/`min` (and the
// prelude spellings) resolve and order correctly. Returns 42 only if
// every check passes.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CMP, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    if cmp::max(3, 9) != 9 { return 1; }
    if cmp::min(3, 9) != 3 { return 2; }
    if max(4, 4) != 4 { return 3; }
    if min(-2, 5) != -2 { return 4; }
    42
}
