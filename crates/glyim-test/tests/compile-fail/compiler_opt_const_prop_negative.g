//@ mode: compile-fail
//@ expect-error-code: C0001
//@ feature: COMPILER-OPT-CONST-PROP, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
const X: i32 = 1 / 0; //~ ERROR division by zero in const evaluation
fn main() {}
