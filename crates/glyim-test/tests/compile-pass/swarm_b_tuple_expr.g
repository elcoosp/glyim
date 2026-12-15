// Compile-pass rung (L1) for LANG-SYN-TUPLE-EXPR: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-SYN-TUPLE-EXPR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let t = (20, 22);
    let (a, b) = t;
    a + b + t.0 - 20
}
