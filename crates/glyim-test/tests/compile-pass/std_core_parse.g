//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PARSE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    "61".parse::<i32>().unwrap()
}
