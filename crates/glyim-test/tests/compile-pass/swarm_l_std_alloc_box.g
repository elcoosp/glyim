// Compile-pass rung (L1) for STD-ALLOC-BOX: with --with-stdlib,
// `Box::new` resolves to the alloc boxed Box and an explicit
// Box<i32> ascription typechecks.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-BOX, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 { let b: Box<i32> = Box::new(21); let c = Box::new(21); if true { 42 } else { 0 } }
