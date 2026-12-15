// Compile-fail rung (L2) for LANG-SYN-ARRAY-LITERAL.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-ARRAY-LITERAL, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let xs = [1, 2, 3];
    let ok: bool = xs; //~ ERROR mismatched types
    0
}
