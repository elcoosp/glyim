// A closure satisfies the `Fn` bound and is called through it.
//@ mode: compile-pass
//@ feature: LANG-CLOSURE-FN-TRAITS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn call<F: Fn() -> i32>(f: F) -> i32 { f() }
fn main() -> i32 { call(|| 3) }
