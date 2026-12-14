// A struct does not implement the callable (`Fn`) traits, so calling it is
// an error rather than an indirect call.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-CLOSURE-FN-TRAITS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct S { v: i32 }
fn main() -> i32 {
    let s = S { v: 1 };
    s() //~ ERROR call to non-function type
}
