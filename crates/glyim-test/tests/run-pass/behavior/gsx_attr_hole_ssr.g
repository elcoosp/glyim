// LANG-VIEW-HOLES runtime fixture: attribute holes (`class={...}`)
// render into the SSR string with attribute escaping (G6) — a quote in
// the value cannot break out of the attribute. `<p class="a&quot;b">hi</p>`
// is 26 bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 26
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let c = "a\"b";
    let view = <p class={c}>"hi"</p>;
    view.len() as i32
}
