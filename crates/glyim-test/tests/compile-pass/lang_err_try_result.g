//@ mode: compile-pass
//@ feature: LANG-ERR-TRY-RESULT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn ok() -> Result<i32, i32> {
    Result::Ok(42)
}
fn main() -> i32 {
    let x = ok()?;
    x
}
