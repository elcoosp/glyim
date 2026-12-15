// GAP-0019: reading a deferred let before assignment is a compile
// error (definite initialization), not a runtime uninitialized read.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-SYN-LET, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut x: i32;
    x + 1 //~ ERROR uninitialized
}
