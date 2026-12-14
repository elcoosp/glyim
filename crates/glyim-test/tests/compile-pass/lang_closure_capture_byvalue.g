// A `move` closure captures its free variable by value.
//@ mode: compile-pass
//@ feature: LANG-CLOSURE-CAPTURE-BYVALUE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let n = 5;
    let f = move || n + 1;
    f()
}
