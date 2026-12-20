// RUNTIME-FFI-PANIC non-aborting witness.
//
// The panic FFI surface is two symbols: `glyim_panic` (always exits 101)
// and `glyim_drop_in_place` (a normal return when there is nothing to
// drop). Both are declared here and both calls are type-checked, but the
// panic call is only reachable behind a branch that is false at runtime,
// so no real panic is triggered. `glyim_drop_in_place` is called with a
// null storage pointer: a native runtime returns immediately without
// invoking the destructor, and on the GAM interpreter an unmodeled extern
// evaluates to a zero value (documented fidelity gap, KNOWN_GAPS
// §externs), so it likewise returns without aborting. main then exits
// normally with 7.
//@ mode: run-pass
//@ expect-exit: 7
//@ feature: RUNTIME-FFI-PANIC, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_panic(msg: *const u8, len: usize) -> !;
    fn glyim_drop_in_place(ptr: *mut u8, drop_fn: extern "C" fn(*mut u8));
}

// A destructor-shaped callback; never invoked because the storage is null.
fn noop_drop(_p: *mut u8) {}

// Type-checks a call to the aborting symbol without ever running it.
fn panic_path() -> i32 {
    let msg = 0u8;
    unsafe { glyim_panic(&msg as *const u8, 1) }
}

fn main() -> i32 {
    if 1 == 0 {
        return panic_path();
    }
    // Null storage: the runtime returns without calling noop_drop.
    unsafe { glyim_drop_in_place(0 as *mut u8, noop_drop) };
    7
}
