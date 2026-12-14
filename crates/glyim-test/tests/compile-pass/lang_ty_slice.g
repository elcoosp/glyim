//@ mode: compile-pass
//@ feature: LANG-TY-SLICE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() { let a = [1, 2, 3]; let s: &[i32] = &a[0..3]; let _ = s.len(); }
