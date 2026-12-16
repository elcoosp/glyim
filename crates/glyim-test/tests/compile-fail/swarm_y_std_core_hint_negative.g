// Compile-fail rung (L2) for STD-CORE-HINT: black_box yields i32, which
// does not typecheck as a bool return. Final-line annotation (no
// trailing newline) because --with-stdlib shifts diagnostic lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-HINT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> bool { hint::black_box(42) } //~ ERROR mismatched types