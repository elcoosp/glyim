//@ mode: compile-pass
//@ feature: COMPILER-BCK-NLL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let mut x = 1;
    let a = &mut x;
    *a = 3;
    let b = &mut x;
    *b = 4;
    *b
}
