// A fn nested in an inner block is invisible after that block ends.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-NESTED-FN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    { fn inner() -> i32 { 42 } }
    inner() //~ ERROR unresolved name `inner`
}
