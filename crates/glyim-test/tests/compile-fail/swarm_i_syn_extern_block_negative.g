// Compile-fail rung (L2) for LANG-SYN-EXTERN-BLOCK: calling a
// function declared in an extern block and assigning its i32 result
// to a bool binding is a hard type error at the call.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-EXTERN-BLOCK, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_abs(x: i32) -> i32;
}
fn main() -> i32 {
    let ok: bool = glyim_abs(1); //~ ERROR mismatched types
    0
}
