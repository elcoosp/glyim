// Compile-fail rung (L2) for STD-STD-THREAD: `ThreadId::from_u64` takes a
// `u64`, so a `bool` is a hard type error. Final-line annotation because
// `--with-stdlib` shifts line numbers.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-STD-THREAD, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let id = ThreadId::from_u64(true); id.to_u64() as i32 } //~ ERROR mismatched types