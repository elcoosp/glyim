//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-ITER, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let s: &[i32] = &[10, 20, 30]; let mut it = s.iter(); let x: i32 = it.next(); x } //~ ERROR mismatched types