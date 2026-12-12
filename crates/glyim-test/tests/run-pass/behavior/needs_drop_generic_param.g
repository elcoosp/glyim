// GAP-0005 regression fixture (was the strict-xfail witness
// `needs_drop_conservative_generic_known_gap.g`): drop glue for a
// generic local `y: T` must run when `T` is instantiated with a Drop
// type. `TyCtx::needs_drop` returns `true` for `Param` (drop-glue
// placement is decided on the generic MIR at lowering time, before
// monomorphization substitutes the concrete type), drop flags are
// entry-initialized to `false` by glyim-lower so arm-local flags read
// defined on every path, and the interpreter's Drop frames discard
// the glue's `()` result instead of clobbering the caller's return
// place — so both backends agree: `Guard::drop` runs exactly once
// and `main` exits 1. (Multi-instantiation GAM body resolution is
// tracked separately as GAP-0010; this fixture instantiates `hold`
// once.)
//@ mode: run-pass
//@ expect-exit: 1
//@ compile-flags: --with-stdlib
//@ feature: COMPILER-LAYOUT-SIZE-ALIGN, COMPILER-BCK-DROP-FLAGS, STD-CORE-OPS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
static mut DROPS: i32 = 0;

struct Guard { _marker: i32 }

impl Drop for Guard {
    fn drop(&mut self) { unsafe { DROPS = DROPS + 1; } }
}

// Generic local, not a parameter: `y: T` is a body-local whose drop glue
// is decided at lowering time against `Param(T)` (needs_drop => false).
// `x` (the parameter) is moved into `y`, so the parameter slot itself is
// never dropped here; `y` is the local whose destructor must run.
fn hold<T>(x: T) {
    let _y: T = x;
}

fn main() -> i32 {
    hold(Guard { _marker: 0 });
    // `Guard::drop` was skipped (needs_drop(Param T) = false at lowering,
    // mono does not re-evaluate), so `DROPS` is still 0.
    let observed: i32 = unsafe { DROPS };
    observed
}
