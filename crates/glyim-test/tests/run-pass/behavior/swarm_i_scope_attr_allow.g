// Run-pass rung (L3, GAM) for LANG-SCOPE-ATTR-ALLOW: `#[allow]` on
// the enclosing fn suppresses the unsafe-fn-call lint and the call
// runs: 37 + 5 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ forbid-warning: call to unsafe function
//@ feature: LANG-SCOPE-ATTR-ALLOW, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
unsafe fn get_value() -> i32 {
    37
}

#[allow(unsafe_fn_call)]
fn main() -> i32 {
    get_value() + 5
}
