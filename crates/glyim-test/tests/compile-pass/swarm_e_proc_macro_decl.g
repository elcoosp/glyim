// Compile-pass rung (L1) for LANG-MACRO-PROC-DECL: `mk!(x)` expands to
// `42` via the proc-macro dep declared in `compile-flags`, so the program
// compiles cleanly. Building the dep cdylib needs the real LLVM backend,
// hence `needs-llvm` (Ignored without GLYIM_TEST_REAL_LLVM).
//@ mode: compile-pass
//@ compile-flags: --proc-macro-deps swarm_e_pm_dep.g.inc
//@ needs-llvm
//@ feature: LANG-MACRO-PROC-DECL, TOOL-TEST-COMPILE-PASS
//@ backends: gam, llvm
fn main() -> i32 { mk!(x) }
