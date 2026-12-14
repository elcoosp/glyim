// A plain integer cannot initialize a `Box<i32>`: the builtin's
// type constructor rejects the mismatch.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-BUILTIN-BOX, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let b: Box<i32> = 5; //~ ERROR mismatched types
    0
}
