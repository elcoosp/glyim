//@ mode: compile-pass
//@ feature: STD-CORE-MARKER, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let x: i32 = 5;
    let y = x.clone();
    x + y
}
