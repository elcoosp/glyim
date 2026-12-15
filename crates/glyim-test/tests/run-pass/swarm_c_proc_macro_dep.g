//@ mode: run-pass
//@ compile-flags: --proc-macro-deps swarm_c_pm_dep.g.inc
//@ needs-llvm
//@ expect-exit: 42
//@ feature: LANG-MACRO-PROC-DECL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 { mk!(x) }
