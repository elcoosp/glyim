// LANG-GSX-VIEWS negative fixture (L2 evidence): an attribute the element
// schema does not declare is rejected by check_gsx (§5.2), pinning the
// GSX diagnostics as real errors rather than silently-ignored input.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-ELEMENTS, LANG-VIEW-VIEWIR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() {
    let _view = <p bogus="x">"hi"</p>; //~ ERROR unknown prop
}
