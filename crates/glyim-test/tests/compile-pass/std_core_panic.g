//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PANIC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    assert!(true);
    if false { panic!("boom"); }
    1
}
