//@ mode: compile-pass
//@ feature: STD-CORE-PTR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let x = 7;
    let p1 = &x as *const i32;
    let p2 = &x as *const i32;
    if p1 == p2 { 1 } else { 0 }
}
