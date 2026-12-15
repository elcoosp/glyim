// Compile-fail rung (L2) for COMPILER-MONO-MONOMORPHIZE: a generic
// function instantiated at i32 yields i32, which does not match the
// bool binding it is assigned to.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-MONO-MONOMORPHIZE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn identity<T>(x: T) -> T { x }
fn main() -> i32 {
    let b: bool = identity(42); //~ ERROR mismatched types
    0
}
