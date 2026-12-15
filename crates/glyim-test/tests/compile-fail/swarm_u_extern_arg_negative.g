// An argument to an extern fn is checked against its declared
// signature: glyim_abs takes i32, a bool argument is a hard error
// (it previously ran with a "unhandled extern; substituting a zero
// value" warning).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-EXTERN-BLOCK, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_abs(x: i32) -> i32;
}
fn main() -> i32 {
    glyim_abs(true) //~ ERROR mismatched types
}
