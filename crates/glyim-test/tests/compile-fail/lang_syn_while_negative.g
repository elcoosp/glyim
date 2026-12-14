//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-WHILE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut i = 0;
    while i { i = i + 1; } //~ ERROR mismatched types
    i
}
