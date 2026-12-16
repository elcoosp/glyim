// hint::black_box is an identity the optimizer must not elide: it
// returns its argument unchanged (42).
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-HINT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 { hint::black_box(42) }
