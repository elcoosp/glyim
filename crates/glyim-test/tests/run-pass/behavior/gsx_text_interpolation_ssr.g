// LANG-VIEW-HOLES runtime fixture: interpolation inside a text literal
// (`"Hello {name}!"`) is split into typed holes at HIR lowering and
// rendered like block holes. `<p>Hello hi!</p>` is 16 bytes, pinned as
// the exit code.
//@ mode: run-pass
//@ expect-exit: 16
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let name = "hi";
    let view = <p>"Hello {name}!"</p>;
    view.len() as i32
}
