// Array literals `[a, b, c]` and repeat syntax `[v; N]` evaluate to
// fixed-size arrays whose elements sum as written (60 + 5 + 5).
//@ mode: run-pass
//@ expect-exit: 70
//@ feature: LANG-SYN-ARRAY-LITERAL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = [10, 20, 30];
    let b = [5; 3];
    a[0] + a[1] + a[2] + b[0] + b[2]
}
