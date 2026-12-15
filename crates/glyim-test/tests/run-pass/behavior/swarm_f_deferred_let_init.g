// Deferred (initializer-less) `let` initialization: the binding is
// introduced by the declaration alone, assigned once below, and only
// then read: `let mut x: i32; x = 42; x` exits 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-LET, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut x: i32;
    x = 42;
    x
}
