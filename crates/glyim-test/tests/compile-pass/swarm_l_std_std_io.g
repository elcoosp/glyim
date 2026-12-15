// Compile-pass rung (L1) for STD-STD-IO: `println!` with --with-stdlib
// compiles cleanly.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-IO, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 { println!("hi"); 42 }
