// Run-pass rung (L3) for STD-ALLOC-BOX: with --with-stdlib, two
// alloc Boxes are constructed and the program exits 42. (Reading
// back through `*box` is not used: the interpreter has no Deref-op
// for aggregates; construction/drop is the exercised shape.)
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-BOX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 { let b: Box<i32> = Box::new(21); let c = Box::new(21); if true { 42 } else { 0 } }
