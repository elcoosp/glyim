//@ mode: compile-pass
//@ feature: LANG-MACRO-BUILTIN-INCLUDE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
include!("../run-pass/include/helper.g");
fn main() -> i32 {
    helper()
}
