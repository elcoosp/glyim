// Compile-fail rung (L2) for LANG-TY-REF: dereferencing a plain
// i32 (not a reference/pointer) is a hard type error.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-REF, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x: i32 = 5;
    *x //~ ERROR cannot dereference non-pointer
}
