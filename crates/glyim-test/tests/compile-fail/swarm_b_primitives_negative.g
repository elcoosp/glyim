// Compile-fail rung (L2) for LANG-TY-PRIMITIVES.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-PRIMITIVES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let ok: bool = 1u8 as i32; //~ ERROR mismatched types
    0
}
