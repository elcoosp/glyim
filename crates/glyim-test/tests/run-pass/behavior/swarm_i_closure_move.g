// Run-pass rung (L3, GAM) for LANG-CLOSURE-MOVE: a `move` closure
// captures its environment by value and runs correctly.
// 25 + 17 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-CLOSURE-MOVE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let n = 17;
    let f = move |x: i32| x + n;
    f(25)
}
