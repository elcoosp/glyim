//@ mode: compile-pass
//@ feature: LANG-SCOPE-STATIC-ITEM, TOOL-TEST-COMPILE-PASS
//@ backends: gam
static VALUE: i32 = 71;
fn main() -> i32 { VALUE }
