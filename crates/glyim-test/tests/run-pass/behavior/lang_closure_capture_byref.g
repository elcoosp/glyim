// Mutable by-reference capture (ByRef(Mut)): the closure writes the
// captured local and the write is visible after the call.
//@ mode: run-pass
//@ expect-exit: 3
//@ feature: LANG-CLOSURE-CAPTURE-BYREF, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut n = 1;
    let mut f = || { n = n + 2; };
    f();
    n
}
