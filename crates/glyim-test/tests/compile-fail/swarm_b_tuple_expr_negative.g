// Compile-fail rung (L2) for LANG-SYN-TUPLE-EXPR.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-TUPLE-EXPR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let t = (1, 2);
    let ok: bool = t.0; //~ ERROR mismatched types
    0
}
