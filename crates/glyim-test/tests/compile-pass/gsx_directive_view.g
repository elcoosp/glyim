// LANG-VIEW-DIRECTIVES positive fixture (L1/L2 evidence): a GSX view
// carrying directive attributes compiles — directives are validated
// against the element schema and their handler expressions checked;
// the SSR slice omits them from the rendered string (rendering itself
// is pinned by the run-pass `gsx_directive_ssr` fixture).
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-DIRECTIVES, LANG-VIEW-SSR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn handler(s: i32) -> i32 { s + 1 }
fn main() {
    let _view = <button on:click={handler}>"go"</button>;
    let _input = <input bind:value="x" />;
}
