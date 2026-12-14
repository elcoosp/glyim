//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-SYN-MUT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut x = 1;
    let a = &mut x;
    let b = &mut x; //~ ERROR cannot borrow
    *a = 3;
    *b = 4;
    *a
}
