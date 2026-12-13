// LANG-VIEW-KEYED-ITER negative fixture (L2 evidence): the v1 SSR fold
// iterates by index and copies elements, so a non-`Copy` element type
// (`String`) takes the clean stage hand-off diagnostic instead of a
// double-freeing rendered string — never a silent mis-render or ICE.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-KEYED-ITER, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let v = ["a", "bb"].to_vec();
    let _view = <ul>{for item in v by item {<li>{item}</li>}}</ul>; //~ ERROR GSX view expressions are compiled by the `glyim-gsx` pipeline stage
    0
}
