// A concrete integer argument must match the extern fn's declared integer
// width: an `i32` where `u32` is declared is a provable type mismatch.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-EXTERN-BLOCK, COMPILER-TI-UNIFICATION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn takes_u32(x: u32) -> i32;
}
fn main() -> i32 {
    let x: i32 = 1;
    takes_u32(x); //~ ERROR mismatched types
    takes_u32(1i32); //~ ERROR mismatched types
    0
}
