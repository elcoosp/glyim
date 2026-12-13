// LANG-VIEW-HOLES negative fixture (L2 evidence): interpolation inside
// a text literal (`"hi {name}"`) is not yet representable in the SSR
// fold slice (the hole is not a checked HIR expression), so the view
// takes the clean stage hand-off diagnostic instead of a partial
// string — never a silent mis-render or an ICE. Block holes
// (`<p>{name}</p>`) are the supported form today.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let name = "hi";
    let _view = <p>"hi {name}"</p>; //~ ERROR GSX view expressions are compiled by the `glyim-gsx` pipeline stage
    0
}
