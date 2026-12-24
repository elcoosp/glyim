// Compile-fail rung (L2) for STD-ALLOC-GLOBALALLOC: `Layout::from_size_align`
// takes two `usize` arguments, so a string argument is a hard type error.
// Final-line annotation (no trailing newline) because --with-stdlib shifts
// diagnostic lines.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-ALLOC-GLOBALALLOC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { match Layout::from_size_align("16", 8) { Result::Ok(_) => 1, Result::Err(_) => 2 } } //~ ERROR mismatched types
