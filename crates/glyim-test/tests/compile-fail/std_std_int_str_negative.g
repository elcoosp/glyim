//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: STD-STD-INT-STR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let t = true.to_string(); //~ ERROR no method `to_string` found
    9
}
