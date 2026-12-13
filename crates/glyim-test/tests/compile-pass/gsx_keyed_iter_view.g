// LANG-VIEW-KEYED-ITER positive fixture (L1/L2 evidence): a keyed
// `for` region compiles — iterable, pattern binding, key expression
// and body fragment all check in the loop scope. (Rendering itself is
// pinned by the run-pass `gsx_keyed_iter_*` fixtures.)
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-KEYED-ITER, LANG-VIEW-SSR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn render(v: Vec<i32>) -> String {
    let view = <ul>{for item in v by item {<li>{item}</li>}}</ul>;
    view
}
fn main() {}
