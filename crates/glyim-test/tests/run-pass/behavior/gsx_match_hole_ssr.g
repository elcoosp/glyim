// LANG-VIEW-HOLES runtime fixture: a `match` hole over GSX arms
// inserts the selected arm's rendering raw. `<p><p>other</p></p>` is
// 19 bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 19
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let n = 2;
    let view = <p>{match n { 1 => <p>"one"</p>, _ => <p>"other"</p> }}</p>;
    view.len() as i32
}
