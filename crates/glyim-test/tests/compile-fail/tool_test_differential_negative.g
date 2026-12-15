// TOOL-TEST-DIFFERENTIAL negative fixture (L2 evidence): a program with a
// hard type error is rejected identically on both backends (the
// differential harness compares diagnostics too).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: TOOL-TEST-DIFFERENTIAL, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn add(a: i32, b: i32) -> i32 { a + b }
fn main() -> i32 {
    let ok: bool = add(1, 2); //~ ERROR mismatched types
    0
}
