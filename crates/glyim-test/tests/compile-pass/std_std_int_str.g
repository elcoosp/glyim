//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-INT-STR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = 42.to_string();
    a.as_str().len() as i32
}
