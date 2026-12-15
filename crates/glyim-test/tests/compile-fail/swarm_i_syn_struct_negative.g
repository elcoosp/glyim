// Compile-fail rung (L2) for LANG-SYN-STRUCT: a struct literal that
// omits a declared field is rejected at the literal.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-STRUCT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Point { x: i32, y: i32 }
fn main() -> i32 {
    let p = Point { x: 1 }; //~ ERROR missing field
    p.x
}
