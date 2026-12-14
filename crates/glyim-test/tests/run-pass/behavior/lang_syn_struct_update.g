//@ mode: run-pass
//@ expect-exit: 52
//@ feature: LANG-SYN-STRUCT, LANG-SYN-STRUCT-UPDATE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P { a: i32, b: i32 }
fn main() -> i32 {
    let p = P { a: 11, b: 23 };
    let q = P { a: 29, ..p };
    // 29 + 23 = 52
    q.a + q.b
}
