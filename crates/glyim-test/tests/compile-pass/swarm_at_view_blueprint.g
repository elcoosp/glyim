// Compile-pass rung (L1) for LANG-VIEW-BLUEPRINTS / LANG-VIEW-REACTIVITY: a
// keyed `for` region is dynamic, so the View IR emits a flat blueprint and
// the ownership analysis marks the region's slots reactive; the SSR slice
// renders it as a string.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: LANG-VIEW-BLUEPRINTS, LANG-VIEW-REACTIVITY, LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-KEYED-ITER, LANG-VIEW-SSR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn render(v: Vec<i32>) -> String {
    let view = <ul class="list">{for item in v by item {<li>{item}</li>}}</ul>;
    view
}
fn main() -> i32 { 0 }
