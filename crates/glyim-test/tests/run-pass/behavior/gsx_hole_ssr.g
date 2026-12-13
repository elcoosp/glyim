// LANG-VIEW-HOLES runtime fixture: a block hole renders the referenced
// value into the SSR string at runtime. `<p>hi</p>` is 9 bytes, pinned
// as the exit code. (Dynamic SSR needs the stdlib string helpers, hence
// --with-stdlib; the fully-static slice needs no assembly.)
//@ mode: run-pass
//@ expect-exit: 9
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let name = "hi";
    let view = <p>{name}</p>;
    view.len() as i32
}
