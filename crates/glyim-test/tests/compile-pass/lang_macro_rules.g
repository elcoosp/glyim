//@ mode: compile-pass
//@ feature: LANG-MACRO-RULES, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let v = vec![1, 2, 3];
    v.len() as i32
}
