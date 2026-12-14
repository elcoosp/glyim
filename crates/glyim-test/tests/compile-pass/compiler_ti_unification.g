//@ mode: compile-pass
//@ feature: COMPILER-TI-UNIFICATION, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn id<T>(x: T) -> T {
    x
}
fn main() -> i32 {
    id(42)
}
