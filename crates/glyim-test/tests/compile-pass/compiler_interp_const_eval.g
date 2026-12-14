//@ mode: compile-pass
//@ feature: COMPILER-INTERP-CONST-EVAL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
const K: i32 = 20 + 22;
fn main() -> i32 {
    K
}
