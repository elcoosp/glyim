// LANG-GSX-VIEWS runtime fixture (L3/L4 evidence): the static view's SSR
// value is exact, on both backends. `<p class="greeting">hello</p>` is 29
// bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 29
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-ELEMENTS, LANG-VIEW-VIEWIR, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let view = <p class="greeting">"hello"</p>;
    view.len() as i32
}
