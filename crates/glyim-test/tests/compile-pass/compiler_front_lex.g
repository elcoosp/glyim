//@ mode: compile-pass
//@ feature: COMPILER-FRONT-LEX, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = 0x10;
    let b = 0b10;
    let c = 1_000;
    a + b + c
}
