//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: STD-ALLOC-VEC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() { let mut v: Vec<i32> = Vec::new(); v.push(true); //~ ERROR mismatched types
}
