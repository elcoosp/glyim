// GAP-0010 regression fixture (was the strict-xfail witness
// `generic_drop_multi_instantiation_known_gap.g`): GAM resolves
// generic callees by (DefId, substitution) — the pipeline publishes
// every instantiation (`MirCompilation::all_bodies`) and the
// interpreter's function table keeps candidates per DefId, selecting
// by argument types at each call site. So `hold::<i32>` runs the
// i32 body (no drop) and `hold::<Guard>` runs the Guard body (one
// drop): both backends agree on exit 1.
//@ mode: run-pass
//@ expect-exit: 1
//@ feature: COMPILER-INTERP-TEST-EXEC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
static mut DROPS: i32 = 0;
struct Guard { _marker: i32 }
impl Drop for Guard {
    fn drop(&mut self) { unsafe { DROPS = DROPS + 1; } }
}
fn hold<T>(x: T) -> i32 {
    let _y: T = x;
    0
}
fn main() -> i32 {
    let a = hold(3i32);
    let b = hold(Guard { _marker: 0 });
    unsafe { DROPS + a + b }
}
