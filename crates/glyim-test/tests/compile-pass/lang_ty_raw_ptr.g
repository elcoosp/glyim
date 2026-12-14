//@ mode: compile-pass
//@ feature: LANG-TY-RAW-PTR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 { let x = 7; let p = &x as *const i32; unsafe { *p } }
