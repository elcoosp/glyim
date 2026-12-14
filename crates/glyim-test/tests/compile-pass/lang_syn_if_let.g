//@ mode: compile-pass
//@ feature: LANG-SYN-IF-LET, TOOL-TEST-COMPILE-PASS
//@ backends: gam
enum E { Some(i32), None }
fn main() -> i32 {
    if let E::Some(x) = E::Some(42) { x } else { 0 }
}
