// Compile-pass rung (L1) for STD-CORE-CMP: the run-pass fixture's
// program compiles cleanly under the assembled stdlib.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CMP, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    if cmp::max(3, 9) != 9 { return 1; }
    if cmp::min(3, 9) != 3 { return 2; }
    if max(4, 4) != 4 { return 3; }
    if min(-2, 5) != -2 { return 4; }
    42
}
