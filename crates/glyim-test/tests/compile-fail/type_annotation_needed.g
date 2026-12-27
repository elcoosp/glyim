//@ mode: compile-fail
//@ feature: COMPILER-TI-UNIFICATION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn make<T>() -> T { }
fn main() -> i32 {
    let _x: bool = make::<i32>(); //~ ERROR mismatched types
    0
}
