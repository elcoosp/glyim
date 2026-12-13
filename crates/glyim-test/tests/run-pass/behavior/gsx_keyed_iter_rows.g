// LANG-VIEW-KEYED-ITER runtime fixture: the loop pattern binds each
// element (struct destructured by field access in holes) and the `by`
// key expression is checked against the bound pattern.
// `<ul><li>10</li><li>20</li></ul>` is 31 bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 31
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-KEYED-ITER, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Row { id: i32, label: i32 }
fn main() -> i32 {
    let v = [Row { id: 1, label: 10 }, Row { id: 2, label: 20 }].to_vec();
    let view = <ul>{for row in v by row.id {<li>{row.label}</li>}}</ul>;
    view.len() as i32
}
