// Deferred (initializer-less) tuple destructure: each leaf binding is
// allocated by the declaration alone, assigned below, and only then
// read: `let (a, b): (i32, i32); a = 20; b = 22; a + b` exits 42.
// GAP-0020: the tuple arm of MIR `bind_pattern` used to no-op when
// there was no initializer place, so no local was ever allocated for
// `a`/`b` and reads panicked the interpreter.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-LET, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let (a, b): (i32, i32);
    a = 20;
    b = 22;
    a + b
}
