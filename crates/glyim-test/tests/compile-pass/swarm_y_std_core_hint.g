// Compile-pass rung (L1) for STD-CORE-HINT.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-HINT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 { hint::black_box(42) }
