//@ mode: compile-pass
//@ feature: LANG-SYN-IF, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let x = 5;
    if x > 3 { 7 } else { 0 }
}
