// COMPILER-LAYOUT-ABI-PASSING: a two-field struct crosses the call boundary
// by value (argument and return) and its fields read back in declaration
// order, exercising the ABI classification path during lowering.
//@ mode: compile-pass
//@ feature: COMPILER-LAYOUT-ABI-PASSING, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Pair { a: i64, b: i64 }
fn make(a: i64, b: i64) -> Pair { Pair { a, b } }
fn sum(p: Pair) -> i64 { p.a + p.b }
fn main() -> i32 { let p = make(20, 22); sum(p) as i32 }
