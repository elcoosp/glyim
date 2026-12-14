//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PARSE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let x: bool = "61".parse::<i32>().unwrap(); 9 } //~ ERROR mismatched types