// TOOL-CLI-OPT-LEVEL: the program compiles at opt-level 2
// (the harness forwards --opt-level= into CrateConfig.opt_level).
//@ mode: compile-pass
//@ compile-flags: --opt-level=2
//@ feature: TOOL-CLI-OPT-LEVEL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn add(a: i32, b: i32) -> i32 { a + b }
fn main() -> i32 { add(20, 22) }
