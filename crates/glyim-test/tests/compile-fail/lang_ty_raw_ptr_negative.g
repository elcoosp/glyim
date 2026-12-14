//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-RAW-PTR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let b = true;
    let p = &b as *const bool;
    unsafe { *p } //~ ERROR mismatched types
}
