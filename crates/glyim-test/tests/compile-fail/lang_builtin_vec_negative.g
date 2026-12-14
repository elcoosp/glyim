//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-BUILTIN-VEC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut v: Vec<i32> = Vec::new();
    v.push(true); //~ ERROR mismatched types
    v.len() as i32
}
