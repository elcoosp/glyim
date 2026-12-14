//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-MEM, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let m = mem::MaybeUninit::new(5); let v: bool = unsafe { m.assume_init() }; 9 } //~ ERROR mismatched types