//@ mode: compile-pass
//@ feature: LANG-BUILTIN-RESULT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let r: Result<i32, i32> = Result::Ok(3);
    r.unwrap()
}
