// Struct update syntax: `P { x: 0, ..base }` overrides x and moves the
// remaining fields from base: 0 + 2 + 40 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-STRUCT-UPDATE, LANG-SYN-STRUCT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P { x: i32, y: i32, z: i32 }
fn main() -> i32 {
    let base = P { x: 1, y: 2, z: 40 };
    let q = P { x: 0, ..base };
    q.x + q.y + q.z
}
