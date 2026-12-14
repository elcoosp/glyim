//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-INTERP-TEST-EXEC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn hold<T>(x: T) -> i32 {
    let _y: T = x;
    0
}
fn main() -> i32 {
    let n = hold(3i32);
    let flag = true;
    n + flag //~ ERROR mismatched types
}
