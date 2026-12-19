// A slice pattern applied to a scalar is rejected when the pattern is
// desugared against the scrutinee type.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-OPT-SLICE-DEGUGAR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn f(a: i32) -> i32 {
    match a { [_] => 1, _ => 0 } //~ ERROR slice pattern requires array or slice type
}
fn main() -> i32 { f(5) }
