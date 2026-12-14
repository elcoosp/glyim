//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-SLICE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() { let s: &[i32] = 42; //~ ERROR mismatched types
    let _ = s; }
