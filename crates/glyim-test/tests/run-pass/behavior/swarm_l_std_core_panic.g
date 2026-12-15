// Run-pass rung (L3) for STD-CORE-PANIC: a literal `panic!("boom")`
// aborts the program with exit code 101 (same exit-code shape as
// run-pass/core/abort_stops.g).
//@ mode: run-pass
//@ expect-exit: 101
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PANIC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 { panic!("boom") }
