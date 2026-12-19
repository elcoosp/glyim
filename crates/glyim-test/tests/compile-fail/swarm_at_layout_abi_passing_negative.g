// An extern "C" call passes a `bool` where the declared ABI parameter is
// `i32`, so the call is rejected at the ABI boundary before layout/codegen.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-LAYOUT-ABI-PASSING, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" { fn abs(x: i32) -> i32; }
fn main() -> i32 {
    abs(true) //~ ERROR mismatched types
}
