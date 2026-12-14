// The value unwrapped by `?` on `Option<i32>` is an `i32`, not a `bool`.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-ERR-TRY-OPTION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn pick(o: Option<i32>) -> Option<bool> {
    let v: bool = o?; //~ ERROR mismatched types
    Option::Some(v)
}
fn main() -> i32 { 0 }
