// TOOL-TEST-DIFFERENTIAL positive fixture (L1 evidence): a program whose
// behavior is comparable across backends compiles cleanly (the
// differential harness runs such run-pass fixtures on both GAM and LLVM
// and asserts they agree).
//@ mode: compile-pass
//@ feature: TOOL-TEST-DIFFERENTIAL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn add(a: i32, b: i32) -> i32 { a + b }
fn main() -> i32 { add(20, 22) }
