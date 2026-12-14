//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-BUILTIN-OPTION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let o: Option<i32> = Option::Some(5);
    let bad: bool = o.unwrap(); //~ ERROR mismatched types
    let _ = bad;
    0
}
