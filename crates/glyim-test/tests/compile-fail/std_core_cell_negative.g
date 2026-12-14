//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CELL, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let c = Cell::new(9); let v: bool = c.get(); 9 } //~ ERROR mismatched types