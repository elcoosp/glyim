// Run-pass rung (L3) for COMPILER-FRONT-HIR: struct-update syntax, a `for`
// loop over a slice (desugared to iterator calls), an `if` and a `match`
// all lower through HIR and execute to the expected value.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-FRONT-HIR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P { x: i32, y: i32 }
fn main() -> i32 {
    let p = P { x: 10, y: 20 };
    let q = P { x: 5, ..p };
    let mut acc = q.x;
    if q.x == 5 { acc = acc + q.y; }
    for n in [1, 2].iter() { acc = acc + *n; }
    match acc { 28 => 42, other => other }
}
