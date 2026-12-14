//@ mode: compile-fail
//@ feature: LANG-SYN-STRUCT-UPDATE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct P { a: i32, b: i32 }
fn main() -> i32 {
    let x: i32 = 5;
    let q = P { a: 29, ..x }; //~ ERROR mismatched types
    q.a + q.b
}
