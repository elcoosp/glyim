//@ mode: compile-pass
//@ feature: LANG-TY-STR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() { let s: &str = "hi"; let _ = s.len(); }
