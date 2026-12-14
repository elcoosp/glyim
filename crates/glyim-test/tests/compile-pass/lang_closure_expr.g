//@ mode: compile-pass
//@ feature: LANG-CLOSURE-EXPR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let f = |x: i32| -> i32 { x + 1 };
    f(5)
}
