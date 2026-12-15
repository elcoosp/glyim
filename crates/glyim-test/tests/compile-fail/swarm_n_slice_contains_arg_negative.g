// Compile-fail rung (L2) for STD-CORE-SLICE: the contains() argument
// must match the slice element type (&bool against an i32 element is
// a hard type error). The annotation sits on the final line (no
// trailing newline) because --with-stdlib shifts diagnostic lines
// (cf. std_alloc_string_negative.g).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-SLICE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { if [10, 20, 30].contains(&true) { 1 } else { 0 } } //~ ERROR mismatched types