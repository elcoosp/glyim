//@ mode: compile-pass
//@ feature: STD-ALLOC-VEC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() { let mut v = Vec::new(); v.push(1); let _ = v.len(); }
