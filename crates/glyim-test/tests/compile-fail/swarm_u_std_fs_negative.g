// Compile-fail rung (L2) for STD-STD-FS: fs::read takes a &str path, so an
// integer argument is a hard type error. Final-line annotation (no trailing
// newline) because --with-stdlib shifts diagnostic lines.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-STD-FS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { match fs::read(42) { Result::Ok(_) => 1, Result::Err(_) => 2 } } //~ ERROR mismatched types