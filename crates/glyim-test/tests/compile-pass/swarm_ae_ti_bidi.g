// COMPILER-TI-BIDI: the expected type `fn(i32) -> i32` flows into the
// closure literal, so `x` is checked as `i32` without an explicit
// annotation (bidirectional checking pushes the type down).
//@ mode: compile-pass
//@ feature: COMPILER-TI-BIDI, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let f: fn(i32) -> i32 = |x| x + 1;
    f(41)
}
