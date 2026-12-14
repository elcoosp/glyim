// Once a `move` closure owns the value, the original binding is moved out.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-CLOSURE-CAPTURE-BYVALUE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let s = "abc";
    let f = move || s;
    let t = s; //~ ERROR use of moved value
    0
}
