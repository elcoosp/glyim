//@ mode: compile-pass
//@ feature: STD-CORE-OPTION, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() { let o = Option::Some(5); let _ = o.unwrap(); }
