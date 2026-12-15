// Compile-fail rung (L2) for STD-CORE-RESULT.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-RESULT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn f() -> Result<i32, i32> { Ok(41) }
fn main() -> bool { f().unwrap() } //~ ERROR mismatched types