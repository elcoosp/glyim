//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SCOPE-SHADOWING, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let y = { let inner = 20; inner };
    inner //~ ERROR unresolved name
}
