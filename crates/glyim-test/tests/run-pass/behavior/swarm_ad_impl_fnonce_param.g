// An `impl FnOnce()` parameter is callable: HIR lowering synthesizes the
// anonymous generic parameter carrying the Fn bound, so typeck registers
// its signature and `f()` resolves instead of "call to non-function type".
//@ mode: run-pass
//@ expect-exit: 7
//@ feature: COMPILER-SOLVE-HRTB, TOOL-TEST-RUN-PASS
//@ backends: gam
fn run(f: impl FnOnce() -> i32) -> i32 {
    f()
}

fn main() -> i32 {
    run(|| 7)
}
