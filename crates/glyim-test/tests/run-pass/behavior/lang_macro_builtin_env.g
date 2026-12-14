// `env!` expands to the variable's value ("PATH" is always set).
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-MACRO-BUILTIN-ENV, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let p = env!("PATH");
    if p == "" { 1 } else { 0 }
}
