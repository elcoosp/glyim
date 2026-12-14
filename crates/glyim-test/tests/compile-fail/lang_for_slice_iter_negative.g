//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-FOR-SLICE-ITER, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut n = 0;
    for x in 5 { n = n + x; } //~ ERROR is not iterable
    n
}
