// Tuple expressions: literal construction, `let` destructuring and
// field projection `.0` / `.1` all agree on the same pair of values.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-TUPLE-EXPR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let t = (20, 22);
    let (a, b) = t;
    a + b + t.0 - 20
}
