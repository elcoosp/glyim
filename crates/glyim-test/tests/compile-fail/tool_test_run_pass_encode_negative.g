//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: TOOL-TEST-RUN-PASS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let x: i32 = true; //~ ERROR mismatched types
    x }
