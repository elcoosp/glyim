// Compile-fail rung (L2) for LANG-SYN-INDEX.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-INDEX, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let a = [10, 20, 30];
    let ok: bool = a[1]; //~ ERROR mismatched types
    0
}
