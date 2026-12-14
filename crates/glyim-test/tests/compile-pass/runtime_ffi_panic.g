//@ mode: compile-pass
//@ feature: RUNTIME-FFI-PANIC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
//@ compile-flags: --with-stdlib
fn main() -> i32 { panic!("boom") }
