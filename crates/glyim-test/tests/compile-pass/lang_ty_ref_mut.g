//@ mode: compile-pass
//@ feature: LANG-TY-REF-MUT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn bump(v: &mut i32) { *v = *v + 1; }
fn main() -> i32 { let mut x = 41; bump(&mut x); x }
