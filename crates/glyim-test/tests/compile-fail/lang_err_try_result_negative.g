//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-ERR-TRY-RESULT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn f() -> Result<i32, bool> {
    let x: Result<i32, i32> = Result::Ok(1);
    let y = x?; //~ ERROR mismatched types
    Result::Ok(y)
}
fn main() -> i32 { 0 }
