//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-MACRO-BUILTIN-INCLUDE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
include!("does_not_exist_xyz.g"); //~ ERROR failed to read included file
//~| ERROR failed to read included file
fn main() -> i32 { 0 }
