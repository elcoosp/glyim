//@ mode: run-pass
//@ expect-exit: 4
//@ feature: COMPILER-BCK-NLL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut x = 1;
    let a = &mut x;
    *a = 3;
    let b = &mut x;
    *b = 4;
    *b
}
