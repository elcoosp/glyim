//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-REF-MUT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut b = true;
    let r: &mut i32 = &mut b; //~ ERROR mismatched types
    *r
}
