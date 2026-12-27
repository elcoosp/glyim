// A turbofish-pinned generic call checks its argument against the
// substituted formal: first::<i32> takes &i32, so &true is a hard
// error (it previously slipped through narrow unification).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GENERIC-WHERE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn first<T>(x: &T) -> T { *x }
fn main() -> i32 {
    first::<i32>(&true) //~ ERROR mismatched types
    //~| ERROR mismatched types
}
