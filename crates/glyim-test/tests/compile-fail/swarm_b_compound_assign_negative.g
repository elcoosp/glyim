// Compound assignment on a non-integer place is a hard type error
// at the compound-assignment expression.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-COMPOUND-ASSIGN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut x: bool = true;
    x += 1; //~ ERROR mismatched types
    0
}
