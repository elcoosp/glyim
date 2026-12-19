// Compile-fail rung (L2) for COMPILER-TI-BIDI: the expected type
// `fn(i32) -> i32` flows into the closure literal, so the closure's
// `bool` parameter annotation conflicts with the `i32` the expected type
// pushes down.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-TI-BIDI, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let f: fn(i32) -> i32 = |x: bool| if x { 1 } else { 0 }; //~ ERROR mismatched types
    f(1)
}
