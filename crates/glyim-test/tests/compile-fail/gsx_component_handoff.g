// LANG-VIEW-HOLES negative fixture (L2 evidence): directive attributes
// on component views are the remaining hand-off shape (component
// resolution itself lands with `glyim-lang-ui`), so the view takes the
// clean stage hand-off diagnostic instead of a partial string — never a
// silent mis-render or an ICE.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn Foo() -> String {
    <p>"x"</p>
}
fn main() -> i32 {
    let h = 0;
    let _view = <Foo on:click={h}/>; //~ ERROR GSX view expressions are compiled by the `glyim-gsx` pipeline stage
    0
}
