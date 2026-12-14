//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-RETURN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn f() -> i32 {
    return true; //~ ERROR mismatched types
}
fn main() -> i32 { f() }
