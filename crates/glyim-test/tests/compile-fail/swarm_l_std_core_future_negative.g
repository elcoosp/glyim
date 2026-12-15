// Compile-fail rung (L2) for STD-CORE-FUTURE: a Poll value does not
// typecheck as bool. Final-line annotation (no trailing newline)
// because --with-stdlib shifts diagnostic lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-FUTURE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let ok: bool = Poll::Ready(1); 0 } //~ ERROR mismatched types