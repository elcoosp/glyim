// CODEGEN-LLVM-EXEC evidence: repeated `push_str` growth drives the
// runtime allocator/realloc linkage of the native executable. The
// linked binary runs and returns 50 (the grown length).
//@ mode: run-pass
//@ expect-exit: 50
//@ compile-flags: --with-stdlib
//@ feature: CODEGEN-LLVM-EXEC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut s = String::new();
    let mut i = 0;
    while i < 50 { s.push_str("a"); i = i + 1; }
    s.len() as i32
}
