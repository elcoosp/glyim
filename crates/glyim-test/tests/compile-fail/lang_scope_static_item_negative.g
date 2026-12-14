//@ mode: compile-fail
//@ expect-error-code: C0001
//@ feature: LANG-SCOPE-STATIC-ITEM, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn f() -> i32 { 1 }
static VALUE: i32 = f(); //~ ERROR const evaluation error
fn main() -> i32 { VALUE }
