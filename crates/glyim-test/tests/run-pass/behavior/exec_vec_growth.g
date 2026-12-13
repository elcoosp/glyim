// CODEGEN-LLVM-EXEC evidence: `Vec` growth (realloc linkage) in the
// native executable. sum(1..=20) + len = 210 + 20 = 230.
//@ mode: run-pass
//@ expect-exit: 230
//@ compile-flags: --with-stdlib
//@ feature: CODEGEN-LLVM-EXEC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut v: Vec<i32> = Vec::new();
    let mut i = 1;
    let mut sum = 0;
    while i <= 20 { v.push(i); sum = sum + i; i = i + 1; }
    sum + v.len() as i32
}
