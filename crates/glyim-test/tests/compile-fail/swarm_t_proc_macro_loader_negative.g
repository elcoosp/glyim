//~ ERROR proc-macro dep
// Compile-fail rung (L2) for COMPILER-PROC-MACRO-LOADER: `--proc-macro-deps`
// names a dependency source file that does not exist, so the loader cannot
// resolve/build the proc-macro cdylib. This fails before any backend work.
//@ mode: compile-fail
//@ compile-flags: --proc-macro-deps swarm_t_proc_macro_loader_negative_missing.g.inc
//@ expect-error-code: X0000
//@ feature: COMPILER-PROC-MACRO-LOADER, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { 0 }
