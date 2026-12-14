// LANG-GSX-VIEWS negative fixture: spreading a non-struct value is
// rejected by check_gsx with a type error, not silently dropped.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() {
    let n: i32 = 1;
    let _view = <p {..n}>"hi"</p>; //~ ERROR spread requires a struct value
}
