//@ mode: compile-pass
//@ feature: LANG-TY-TUPLE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn pair() -> (i32, i32) { (11, 22) }
fn main() -> i32 { let (a, b) = pair(); a + b }
