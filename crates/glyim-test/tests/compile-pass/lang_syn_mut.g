//@ mode: compile-pass
//@ feature: LANG-SYN-MUT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let mut x = 1;
    x = 42;
    x
}
