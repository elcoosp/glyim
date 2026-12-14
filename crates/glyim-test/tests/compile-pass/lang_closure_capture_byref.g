// Immutable capture: the closure borrows `n` by reference (ByRef(Not)).
//@ mode: compile-pass
//@ feature: LANG-CLOSURE-CAPTURE-BYREF, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let n = 1;
    let f = |x: i32| x + n;
    f(2)
}
