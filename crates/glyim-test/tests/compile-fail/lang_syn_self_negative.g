//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-SELF, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn f() -> i32 {
    let x = self; //~ ERROR unresolved name
    0
}
fn main() -> i32 { f() }
