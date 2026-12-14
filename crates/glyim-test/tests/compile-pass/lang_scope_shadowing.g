//@ mode: compile-pass
//@ feature: LANG-SCOPE-SHADOWING, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let x = 5;
    let y = { let x = 20; x };
    x + y
}
