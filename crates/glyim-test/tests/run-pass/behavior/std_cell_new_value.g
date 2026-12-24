// `Cell::new(value)` must store its argument (the builtin one-argument
// constructor arm used to zero the destination in LLVM codegen).
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-CORE-CELL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let c = Cell::new(1usize);
    if c.get() == 1usize { 42 } else { 7 }
}
