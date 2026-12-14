// `line!` expands to a positive line number at run time.
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-MACRO-BUILTIN-SRC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let l = line!();
    if l > 0 { 0 } else { 1 }
}
