// Compile-fail rung (L2) for STD-STD-IO: println! yields (), which
// does not typecheck as i32. Final-line annotation (no trailing
// newline) because --with-stdlib shifts diagnostic lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-IO, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let x: i32 = println!("hi"); x } //~ ERROR mismatched types