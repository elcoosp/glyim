//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-CLOSURE-EXPR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x: i32 = 5;
    x(1) //~ ERROR call to non-function type
}
