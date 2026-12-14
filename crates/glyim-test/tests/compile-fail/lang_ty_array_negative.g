//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-ARRAY, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let a: [i32; 3] = [1, 2]; //~ ERROR mismatched array lengths
    a[0]
}
