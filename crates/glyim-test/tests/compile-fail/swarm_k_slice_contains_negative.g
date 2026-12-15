// Compile-fail rung (L2) for STD-CORE-SLICE: contains() yields bool,
// which does not typecheck as the i32 return. The annotation sits on
// the final line (no trailing newline) because --with-stdlib shifts
// diagnostic lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-SLICE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { if [10, 20, 30].contains(&20) { true } else { false } } //~ ERROR mismatched types