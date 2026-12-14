// CODEGEN-LLVM-LTO evidence: multi-function program whose cross-CGU
// calls and composite ABI the thin-LTO merge must preserve (the
// merge itself is pinned by the `thin_lto_e2e` integration test and
// the fat-error unit contract). a+b+c+d = 1+2+3+4 = 10, plus
// struct-by-value add = 42; total 52.
//@ mode: run-pass
//@ expect-exit: 52
//@ feature: CODEGEN-LLVM-LTO, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn a() -> i32 { 1 }
fn b() -> i32 { 2 }
fn c() -> i32 { 3 }
fn d() -> i32 { 4 }
fn main() -> i32 { a() + b() + c() + d() + add(Pair { a: 20, b: 22 }) }
