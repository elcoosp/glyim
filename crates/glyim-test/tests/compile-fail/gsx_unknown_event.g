// LANG-VIEW-DIRECTIVES negative fixture (L2 evidence): an `on:` directive
// naming an event the element's schema does not declare is a hard
// type error (GSX-in-Glyim §5.2). Without stdlib assembly the view also
// takes the stage hand-off diagnostic, annotated second via continuation.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-DIRECTIVES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn handler(s: i32) -> i32 { s + 1 }
fn main() -> i32 {
    let _view = <button on:hover={handler}>"go"</button>; //~ ERROR unknown event `on:hover`
    //~| ERROR GSX view expressions are compiled by the `glyim-gsx` pipeline stage
    0
}
