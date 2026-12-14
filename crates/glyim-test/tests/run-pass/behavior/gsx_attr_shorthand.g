// LANG-VIEW-HOLES runtime fixture: shorthand attributes (`{class}`)
// desugar to `class={class}` (§3.2) and render like explicit holes.
// `<p class="greeting">hi</p>` is 26 bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 26
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let class = "greeting";
    let view = <p {class}>"hi"</p>;
    view.len() as i32
}
