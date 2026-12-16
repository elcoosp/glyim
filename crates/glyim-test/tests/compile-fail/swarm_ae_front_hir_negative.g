// COMPILER-FRONT-HIR negative: a struct literal omitting a field is rejected
// while lowering the expression to HIR (the checker names the missing field).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-FRONT-HIR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct P { a: i32, b: i32 }
fn main() -> i32 { let p = P { a: 1 }; 0 } //~ ERROR missing field