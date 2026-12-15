// Run-pass rung (L3) for STD-ALLOC-RAWVEC: a fresh RawVec reports
// capacity 0 and main exits 42. (reserve() is not used: it hits an
// internal backend gap on the `max` builtin.)
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-RAWVEC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 { let v: RawVec<i32> = RawVec::new(); if v.capacity() == 0 { 42 } else { 1 } }
