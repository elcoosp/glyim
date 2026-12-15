// TOOL-CLI-TARGET: the program compiles for an explicit
// aarch64-apple-darwin target triple (forwarded by the harness
// into CrateConfig.target_triple).
//@ mode: compile-pass
//@ compile-flags: --target=aarch64-apple-darwin
//@ feature: TOOL-CLI-TARGET, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn main() -> i32 { add(Pair { a: 20, b: 22 }) }
