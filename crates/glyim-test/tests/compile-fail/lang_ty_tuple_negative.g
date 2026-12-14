//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-TUPLE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn pair() -> (i32, i32) {
    (11, 22, 33) //~ ERROR mismatched types
}
fn main() -> i32 {
    let (a, b) = pair();
    a + b
}
