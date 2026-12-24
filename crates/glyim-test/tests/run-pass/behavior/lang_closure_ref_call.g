// Calling a closure through a reference (`f()` where `f: &F`, `F: Fn`)
// peels the reference in the interpreter and in LLVM codegen.
//@ mode: run-pass
//@ expect-exit: 3
//@ feature: LANG-CLOSURE-FN-TRAITS, LANG-CLOSURE-CAPTURE-BYREF, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn call_ref<F: Fn() -> i32>(f: &F) -> i32 { f() }
fn main() -> i32 {
    let g = || 3;
    call_ref(&g)
}
