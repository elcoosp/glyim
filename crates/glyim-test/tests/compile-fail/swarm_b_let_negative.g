// A `let` type ascription that disagrees with the initializer is a
// hard type error at the binding.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-LET, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x: bool = 1; //~ ERROR mismatched types
    0
}
