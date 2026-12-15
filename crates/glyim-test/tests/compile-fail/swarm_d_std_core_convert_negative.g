// Compile-fail rung (L2) for STD-CORE-CONVERT.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CONVERT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> bool { 42.to_string() } //~ ERROR mismatched types