// Compile-fail rung (L2) for STD-STD-ENV: env::var takes &str, an
// integer argument is a hard type error. Final-line annotation (no
// trailing newline) because --with-stdlib shifts diagnostic lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-ENV, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { match env::var(42) { Result::Ok(_) => 1, Result::Err(_) => 2 } } //~ ERROR mismatched types