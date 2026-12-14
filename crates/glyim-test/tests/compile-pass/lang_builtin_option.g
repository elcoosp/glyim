//@ mode: compile-pass
//@ feature: LANG-BUILTIN-OPTION, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let o = Option::Some(5);
    o.unwrap()
}
