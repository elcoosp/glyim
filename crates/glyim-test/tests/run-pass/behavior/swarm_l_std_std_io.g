// Run-pass rung (L3) for STD-STD-IO: `println!` executes under the
// interpreter and main returns 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-IO, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 { println!("hi"); 42 }
