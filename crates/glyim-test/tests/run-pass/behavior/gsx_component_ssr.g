// LANG-GSX-VIEWS runtime fixture: a component view (`<Foo/>`) resolves
// through the def-map like any function and renders raw (already markup)
// into the enclosing view's SSR string. `<p><p>hi</p></p>` is 16 bytes,
// pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 16
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn Foo() -> String {
    let h = "hi";
    <p>{h}</p>
}
fn main() -> i32 {
    let view = <p><Foo /></p>;
    view.len() as i32
}
