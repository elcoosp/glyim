// Compile-fail rung (L2) for LANG-MATCH-GUARDS: a match guard whose
// comparison operand is a bool instead of an integer is a hard type
// error in the guard expression.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-MATCH-GUARDS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x = 5;
    match x {
        n if n > true => 1, //~ ERROR mismatched types
        _ => 0,
    }
}
