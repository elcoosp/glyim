//@ mode: compile-pass
//@ feature: LANG-CLOSURE-MOVE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let n = 41;
    let f = move |x: i32| x + n;
    f(1)
}
