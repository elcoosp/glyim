// Index expressions: a variable `usize` index into an array plus a
// nested array index. a[1] = 9 and n[1][1] = 12; 9 + 12 = 21.
//@ mode: run-pass
//@ expect-exit: 21
//@ feature: LANG-SYN-INDEX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = [3, 9, 27];
    let i = 1usize;
    let n = [[1, 2], [30, 12]];
    a[i] + n[1][1]
}
