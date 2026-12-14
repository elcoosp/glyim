//@ mode: compile-pass
//@ feature: LANG-SYN-CONST-ITEM, TOOL-TEST-COMPILE-PASS
//@ backends: gam
const LIMIT: i32 = 42;
fn main() -> i32 { LIMIT }
