// Compile-fail rung (L2) for STD-CORE-CMP: cmp::max yields i32, which
// does not typecheck as a bool return. The annotation sits on the final
// line (no trailing newline) because --with-stdlib shifts diagnostic
// lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CMP, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> bool { cmp::max(3, 9) } //~ ERROR mismatched types