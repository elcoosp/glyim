// LANG-VIEW-HOLES runtime fixture: hole values are HTML-text-escaped
// (G6) and non-string holes render via `to_string`. `<p>&lt;b&gt;42</p>`
// is 18 bytes, pinned as the exit code: the `<b>` in the value cannot
// inject markup, and the integer hole renders as `42`.
//@ mode: run-pass
//@ expect-exit: 18
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let name = "<b>";
    let n = 42;
    let view = <p>{name}{n}</p>;
    view.len() as i32
}
