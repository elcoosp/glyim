//@ mode: compile-pass
//@ feature: LANG-SYN-STRUCT-UPDATE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct P { a: i32, b: i32 }
fn main() -> i32 {
    let p = P { a: 11, b: 23 };
    let q = P { a: 29, ..p };
    q.a + q.b
}
