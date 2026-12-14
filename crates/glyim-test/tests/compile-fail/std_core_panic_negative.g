//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PANIC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { panic!(123); 1 } //~ ERROR mismatched types