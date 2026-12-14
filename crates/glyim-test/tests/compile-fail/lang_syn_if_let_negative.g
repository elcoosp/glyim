//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-IF-LET, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
enum E { Some(i32), None }
fn main() -> i32 {
    if let E::Some(x) = 42 { x } else { 0 } //~ ERROR mismatched types
}
