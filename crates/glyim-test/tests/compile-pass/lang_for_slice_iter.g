//@ mode: compile-pass
//@ feature: LANG-FOR-SLICE-ITER, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = [7, 8, 9];
    let s: &[i32] = &a;
    let mut n = 0;
    for x in s {
        n = n + *x;
    }
    n
}
