// Wildcard rest in struct patterns: `P { x, .. }` binds x and ignores
// y/z, `P { y: b, .. }` renames y. 10 + 30 + p.z = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-MATCH-GUARDS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P { x: i32, y: i32, z: i32 }
fn main() -> i32 {
    let p = P { x: 10, y: 30, z: 2 };
    let P { x, .. } = p;
    let P { y: b, .. } = p;
    x + b + p.z
}
