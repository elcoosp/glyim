// LANG-VIEW-HOLES runtime fixture: an `if` hole whose branches are
// GSX views inserts the rendered branch raw (already markup — the
// fold must not escape it a second time). `<p><p>yes</p></p>` is 17
// bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 17
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let flag = true;
    let view = <p>{if flag {<p>"yes"</p>} else {<p>"no"</p>}}</p>;
    view.len() as i32
}
