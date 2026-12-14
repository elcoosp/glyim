//@ mode: compile-pass
//@ feature: COMPILER-OPT-CONST-PROP, TOOL-TEST-COMPILE-PASS
//@ backends: gam
const X: i32 = 6 * 7;
fn main() -> i32 { X }
