// Compile-fail rung (L2) for STD-STD-TIME: a Duration does not typecheck
// as bool. Final-line annotation (no trailing newline) because
// --with-stdlib shifts diagnostic lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-TIME, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let b: bool = Duration::from_secs(1); 0 } //~ ERROR mismatched types