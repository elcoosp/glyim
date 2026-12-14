// LANG-VIEW-HOLES negative fixture (L2 evidence): component views are
// not yet representable in the SSR fold slice (component resolution
// lands with `glyim-lang-ui`), so the view takes the clean stage
// hand-off diagnostic instead of a partial string — never a silent
// mis-render or an ICE.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let _view = <Foo />; //~ ERROR GSX view expressions are compiled by the `glyim-gsx` pipeline stage
    0
}
