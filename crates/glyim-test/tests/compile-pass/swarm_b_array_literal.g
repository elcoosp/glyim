// Compile-pass rung (L1) for LANG-SYN-ARRAY-LITERAL: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-SYN-ARRAY-LITERAL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = [10, 20, 30];
    let b = [5; 3];
    a[0] + a[1] + a[2] + b[0] + b[2]
}
