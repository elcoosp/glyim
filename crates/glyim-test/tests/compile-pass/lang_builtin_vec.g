//@ mode: compile-pass
//@ feature: LANG-BUILTIN-VEC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    v.len() as i32
}
