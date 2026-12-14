//@ mode: compile-pass
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    String::new().len() as i32
}
