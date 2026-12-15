// Compile-fail rung (L2) for LANG-MATCH-GUARDS: a match guard that is
// not bool (here an i32 binding) is a hard type error at the guard.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-MATCH-GUARDS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let n = 5;
    match n {
        _ if n => 1, //~ ERROR mismatched types
        _ => 2,
    }
}
