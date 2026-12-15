// Deferred (initializer-less) slice/array destructure: each leaf
// binding is allocated by the declaration alone, assigned below, and
// only then read: `let [a, b]: [i32; 2]; a = 20; b = 22; a + b`
// exits 42.
// The slice arm of MIR `bind_pattern` used to no-op when there was
// no initializer place (no local was ever allocated for `a`/`b`),
// and typeck's slice-pattern arm typed the first element as the
// whole array type instead of the element type (T0001).
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-LET, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let [a, b]: [i32; 2];
    a = 20;
    b = 22;
    a + b
}
