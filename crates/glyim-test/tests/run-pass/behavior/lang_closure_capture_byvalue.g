// By-value capture of an integer returns 6 from the closure.
//@ mode: run-pass
//@ expect-exit: 6
//@ feature: LANG-CLOSURE-CAPTURE-BYVALUE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let n = 5;
    let f = move || n + 1;
    f()
}
