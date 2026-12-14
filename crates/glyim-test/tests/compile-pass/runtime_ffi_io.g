//@ mode: compile-pass
//@ feature: RUNTIME-FFI-IO, TOOL-TEST-COMPILE-PASS
//@ backends: gam
//@ compile-flags: --with-stdlib
fn main() -> i32 { println("hi"); 0 }
