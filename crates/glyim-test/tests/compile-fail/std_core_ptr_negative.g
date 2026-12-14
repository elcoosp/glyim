//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: STD-CORE-PTR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x = 7;
    let p: *const bool = &x as *const i32; //~ ERROR mismatched types
    9
}
