// Pushing a vector into itself unifies the element variable with the vector
// type that contains it, so the occurs check rejects the infinite type.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-TI-OCCURS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut v = Vec::new();
    v.push(v); //~ ERROR cannot construct infinite type
    0
}
