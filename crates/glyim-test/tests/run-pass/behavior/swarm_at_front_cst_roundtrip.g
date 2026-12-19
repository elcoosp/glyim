// Run-pass rung (L3) for COMPILER-FRONT-CST-ROUNDTRIP: comments, a nested
// generic struct literal, a range expression and a block comment all
// round-trip losslessly through the CST before lowering and execute.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-FRONT-CST-ROUNDTRIP, TOOL-TEST-RUN-PASS
//@ backends: gam
struct Pair<A, B> { a: A, b: B }
fn main() -> i32 {
    /* block comment */ let p = Pair { a: 1i32, b: true }; // trailing
    let r = 0..10;
    let _ = r;
    if p.b { p.a + 41 } else { 0 }
}
