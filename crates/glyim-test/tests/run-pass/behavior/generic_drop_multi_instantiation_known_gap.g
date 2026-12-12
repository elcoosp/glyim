// Strict-xfail witness for GAP-0010 (found while closing GAP-0005):
// the reference interpreter (GAM) resolves callees by `DefId` only
// (`function_table: FxHashMap<DefId, Body>` in glyim-mir-interp), so
// when a generic function is instantiated at two different types,
// the monomorphized bodies collide on the same key and the LAST
// registered (substituted) body executes for BOTH call sites.
//
// `hold::<i32>` therefore runs the `hold::<Guard>`-substituted body:
// its `_y` local is Guard-typed, so scope-end drop glue runs
// `Guard::drop` on the i32 value and `DROPS` increments where it
// must not. The native LLVM backend (per-instantiation symbols)
// counts exactly one drop and exits 1; GAM counts two and exits 2.
// While GAP-0010 is open this fixture pins the GAM (wrong) exit 2;
// when the interpreter keys bodies by (DefId, substitution) the run
// exits 1 and the fixture FAILS with `known-gap GAP-0010 closed` —
// retire the witness and pin exit 1 in the same change.
//
// The class is pre-existing (any type-substituted semantic
// difference between instantiations mis-executes in GAM); closing
// GAP-0005 (drop glue for generic locals) merely made it observable
// via destructor counts.
//@ mode: run-pass
//@ expect-exit: 2
//@ feature: COMPILER-INTERP-TEST-EXEC, TOOL-TEST-RUN-PASS
//@ backends: gam
//@ known-gap: GAP-0010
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
