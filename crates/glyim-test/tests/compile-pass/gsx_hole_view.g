// LANG-VIEW-HOLES positive fixture (L1/L2 evidence): a GSX view with
// block holes compiles — holes are checked with their declared types
// and folded into the runtime SSR string construction. (Rendering
// itself is pinned by the run-pass `gsx_hole_*_ssr` fixtures.)
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn render(name: &str, n: i32) -> String {
    let view = <p>{name}{n}</p>;
    view
}
fn render_attr(cls: &str) -> String {
    let view = <p class={cls}>"hi"</p>;
    view
}
fn main() {}
