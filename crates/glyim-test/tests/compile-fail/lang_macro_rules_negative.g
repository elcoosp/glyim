//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-MACRO-RULES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
macro_rules! m {
    ($x:expr) => { $x + 1 };
}
fn main() -> i32 {
    m!(1, 2) //~ ERROR no matching macro arm
    //~^^^^ ERROR unresolved name
    // Second diag is from the harness pipeline on the expanded source (line-shifted); caret offset targets it.
}
