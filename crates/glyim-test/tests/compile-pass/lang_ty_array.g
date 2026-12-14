//@ mode: compile-pass
//@ feature: LANG-TY-ARRAY, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = [1, 2, 3];
    a[0] + a[1] + a[2]
}
