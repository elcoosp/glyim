// COMPILER-MONO-CGU: several monomorphized items (generic `square` at i64,
// `sum` and `main`) give the codegen-unit partitioner more than one item to
// distribute, and the program still lowers cleanly.
//@ mode: compile-pass
//@ feature: COMPILER-MONO-CGU, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn square<T>(x: T) -> T { x * x }
fn sum(a: i64, b: i64) -> i64 { a + b }
fn main() -> i32 { sum(square(3i64), square(4i64)) as i32 }
