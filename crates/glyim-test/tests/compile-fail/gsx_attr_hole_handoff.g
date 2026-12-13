// LANG-VIEW-HOLES negative fixture (L2 evidence): dynamic attribute
// holes (`class={...}`) are not yet representable in the SSR fold slice,
// so the view takes the clean stage hand-off diagnostic instead of a
// partial string — never a silent mis-render or an ICE.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let c = "greeting";
    let view = <p class={c}>"hello"</p>; //~ ERROR GSX view expressions are compiled by the `glyim-gsx` pipeline stage
    0
}
