// Compile-pass rung (L1) for STD-CORE-SLICE: the run-pass fixture's
// program compiles cleanly under the assembled stdlib.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-SLICE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = [10, 20, 30];
    let e: [i32; 0] = [];
    if !a.contains(&20) { return 1; }
    if a.contains(&99) { return 1; }
    if a.is_empty() { return 1; }
    if !e.is_empty() { return 1; }
    42
}
