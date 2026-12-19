// A free-function call is checked against the callee's declared signature:
// both an extra argument and a missing one are hard type errors (the callee
// is never reached with a mismatched argument list).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-FN-DEF, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn one(x: i32) -> i32 { x }
fn main() -> i32 {
    one(1, 2); //~ ERROR this function takes 1 argument(s) but 2 were supplied
    one() //~ ERROR this function takes 1 argument(s) but 0 were supplied
}
