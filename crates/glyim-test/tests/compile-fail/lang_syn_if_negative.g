//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-IF, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x = 1;
    if x { 7 } else { 0 } //~ ERROR mismatched types
}
