// Compile-fail rung (L2) for LANG-VIEW-SSR: a static GSX view's SSR
// value is a string, so binding it to an i32 is a hard type error.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-ELEMENTS, LANG-VIEW-VIEWIR, LANG-VIEW-SSR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let v: i32 = <p>"hi"</p>; //~ ERROR mismatched types
    v
}
