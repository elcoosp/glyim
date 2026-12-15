// Compile-fail rung (L2) for STD-ALLOC-RAWVEC: a RawVec value does
// not typecheck as bool. Final-line annotation (no trailing
// newline) because --with-stdlib shifts diagnostic lines.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-RAWVEC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let ok: bool = RawVec::new(); 0 } //~ ERROR mismatched types