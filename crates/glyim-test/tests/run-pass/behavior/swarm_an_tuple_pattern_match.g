// Nested tuple patterns in a match scrutinee: (40, (2, 3)) destructures
// as (a, (b, _)) -> a + b = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-MATCH-GUARDS, LANG-SYN-TUPLE-EXPR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let t = (40, (2, 3));
    match t { (a, (b, _)) => a + b }
}
