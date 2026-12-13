// CODEGEN-LLVM-OBJ positive fixture (L1 evidence): ABI-shaped
// signatures (composite by-value, tuple return, array by-value, f64)
// type-check and lower through the object-emission pipeline.
//@ mode: compile-pass
//@ feature: CODEGEN-LLVM-OBJ, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn make() -> Pair { Pair { a: 1, b: 2 } }
fn split() -> (i32, i32) { (1, 2) }
fn sum3(xs: [i32; 3]) -> i32 { xs[0] + xs[1] + xs[2] }
fn vol(r: f64) -> f64 { r * r }
fn main() {}
