// CODEGEN-LLVM-CROSS-AARCH64 positive fixture (L1 evidence):
// ABI-shaped signatures compile for foreign-triple object emission.
//@ mode: compile-pass
//@ feature: CODEGEN-LLVM-CROSS-AARCH64, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn split() -> (i32, i32) { (1, 2) }
fn sum3(xs: [i32; 3]) -> i32 { xs[0] + xs[1] + xs[2] }
fn vol(r: f64) -> f64 { r * r }
fn main() {}
