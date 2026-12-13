// LANG-VIEW-KEYED-ITER runtime fixture: a keyed `for` region renders
// its body once per element into the SSR string.
// `<ul><li>10</li><li>20</li><li>30</li></ul>` is 42 bytes, pinned as
// the exit code. (v1 fold: Vec/array/slice of Copy elements; the `by`
// key is checked but identity-only in SSR.)
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-KEYED-ITER, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let v = [10, 20, 30].to_vec();
    let view = <ul>{for item in v by item {<li>{item}</li>}}</ul>;
    view.len() as i32
}
