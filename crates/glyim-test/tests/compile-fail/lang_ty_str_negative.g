//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-STR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() { let s: &str = 42; //~ ERROR mismatched types
    let _ = s; }
