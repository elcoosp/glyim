// Calling a closure through an `Fn` bound returns its 3.
//@ mode: run-pass
//@ expect-exit: 3
//@ feature: LANG-CLOSURE-FN-TRAITS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn call<F: Fn() -> i32>(f: F) -> i32 { f() }
fn main() -> i32 { call(|| 3) }
