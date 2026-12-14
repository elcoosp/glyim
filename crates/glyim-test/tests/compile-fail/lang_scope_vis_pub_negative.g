// A `pub fn` keeps its ordinary call arity: `f` takes no arguments.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SCOPE-VIS-PUB, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
pub fn f() -> i32 { 1 }
fn main() -> i32 { f(1) } //~ ERROR takes 0 argument
