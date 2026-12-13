// LANG-VIEW-DIRECTIVES runtime fixture: a directive attribute
// (`on:click={...}`) is validated and checked (the handler expression
// type-checks) but omitted from the SSR string in this slice — no
// hydration listener wiring yet. `<button>go</button>` is 19 bytes,
// pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 19
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-DIRECTIVES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn handler(s: i32) -> i32 { s + 1 }
fn main() -> i32 {
    let view = <button on:click={handler}>"go"</button>;
    view.len() as i32
}
