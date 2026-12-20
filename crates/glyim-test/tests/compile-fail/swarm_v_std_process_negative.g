// Compile-fail rung (L2) for STD-STD-PROCESS: Command::new takes a &str
// program path, so an integer argument is a hard type error. Final-line
// annotation (no trailing newline) because --with-stdlib shifts diagnostic
// lines.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-STD-PROCESS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { match process::Command::new(42).spawn() { Result::Ok(_) => 1, Result::Err(_) => 2 } } //~ ERROR mismatched types