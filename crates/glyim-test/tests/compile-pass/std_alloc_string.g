//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-STRING, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let s = String::from("abc");
    s.len() as i32
}
