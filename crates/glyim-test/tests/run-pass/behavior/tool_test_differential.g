// TOOL-TEST-DIFFERENTIAL runtime fixture (L3+L4 evidence): a program the
// differential harness runs on BOTH backends and requires to agree on
// exit code and stdout. Deliberately exercises shapes both backends
// support: integer arithmetic, a struct by value, and a String.
//@ mode: run-pass
//@ expect-exit: 44
//@ compile-flags: --with-stdlib
//@ feature: TOOL-TEST-DIFFERENTIAL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn main() -> i32 {
    let s = String::from("hi");
    add(Pair { a: 20, b: 22 }) + s.len() as i32
}
