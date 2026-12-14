//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-BUILTIN-RESULT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let bad: bool = Result::Ok(3).unwrap(); //~ ERROR mismatched types
    let _ = bad;
    0
}
