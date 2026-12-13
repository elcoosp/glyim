// LANG-GSX-VIEWS positive fixture (L1/L2 evidence): a fully static GSX
// view is compiled by the wired slice of the glyim-gsx stage into its
// SSR string value. No holes, no dynamic attributes.
//@ mode: compile-pass
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-ELEMENTS, LANG-VIEW-VIEWIR, LANG-VIEW-SSR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() {
    let _view = <p class="greeting">"hello"</p>;
    let _frag = <><p>"a"</p><p>"b"</p></>;
}
