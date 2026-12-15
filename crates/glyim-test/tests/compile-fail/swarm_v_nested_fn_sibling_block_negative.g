// A fn nested in one block is invisible in a sibling block.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-NESTED-FN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    { fn value() -> i32 { 1 } }
    { value() } //~ ERROR unresolved name `value`
}
