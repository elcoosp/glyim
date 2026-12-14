// `stringify!` expands to `str`, which cannot be stored in an `i32` binding.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-MACRO-BUILTIN-STR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x: i32 = stringify!(abc); //~ ERROR mismatched types
    0
}
