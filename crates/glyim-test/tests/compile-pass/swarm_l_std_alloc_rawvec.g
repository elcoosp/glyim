// Compile-pass rung (L1) for STD-ALLOC-RAWVEC: with --with-stdlib,
// `RawVec::new()` and `capacity()` typecheck with an explicit
// RawVec<i32> ascription.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-RAWVEC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 { let v: RawVec<i32> = RawVec::new(); if v.capacity() == 0 { 42 } else { 1 } }
