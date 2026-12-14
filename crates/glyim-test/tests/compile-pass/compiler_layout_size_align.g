//@ mode: compile-pass
//@ feature: COMPILER-LAYOUT-SIZE-ALIGN, TOOL-TEST-COMPILE-PASS
//@ backends: gam
//@ compile-flags: --with-stdlib
fn main() -> i32 { mem::size_of::<i32>() as i32 }
