// A by-reference capture whose closure returns `str` cannot be used where
// `i32` is expected.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-CLOSURE-CAPTURE-BYREF, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let s = "hi";
    let f = || s;
    f() //~ ERROR mismatched types
}
