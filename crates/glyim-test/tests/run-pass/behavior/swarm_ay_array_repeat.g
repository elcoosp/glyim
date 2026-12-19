// Array repeat expression `[expr; N]` builds an N-element array, indexed at
// both ends.
//@ mode: run-pass
//@ expect-exit: 14
//@ feature: LANG-SYN-ARRAY-LITERAL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = [7; 6];
    a[0] + a[5]
}
