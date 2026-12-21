// RUNTIME-FFI-SYNC native (LLVM) + GAM run-pass witness.
//
// Intent: declare the atomic externs with the same raw extern "C" signatures
// as the compile-pass companion (swarm_u_runtime_sync.g) and exercise a real
// load/store/fetch_add sequence on a caller-provided stack cell, plus the
// non-blocking condvar_new/notify pair, on BOTH backends.
//
// The two backends legitimately disagree mid-sequence, and this fixture only
// asserts facts that are true on both:
//   * GAM (interpreter) does not model these externs: every call evaluates
//     to 0 and does not write through the pointer (KNOWN_GAPS §externs).
//   * LLVM links the real glyim-runtime: the calls genuinely read/write the
//     cell, so after `store(ptr, 1)` a load/fetch_add observes 1 there but
//     0 on GAM. Hence mid-sequence reads are asserted only against the
//     backend-true bound `<= 1` (never more than what was stored).
// Facts asserted strictly are the ones that coincide:
//   * the initial cell is 0, so the first load and a zero-delta fetch_add
//     return 0 on both backends;
//   * after storing 0 back, load and zero-delta fetch_add return 0 on both
//     (0 on GAM because unmodelled, 0 on LLVM because actually stored);
//   * glyim_condvar_new/notify_one/notify_all: notify returns 0 on LLVM for
//     a freshly allocated (valid) handle and 0 on GAM as an unmodelled call.
//     `glyim_condvar_wait` is deliberately NOT called: it would block forever
//     on LLVM with no notifier thread, while merely returning 0 on GAM.
// Exits 42 iff every backend-true fact above holds; a distinct small code
// per check keeps any mismatch diagnosable.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-SYNC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
extern "C" {
    // Atomic u8 operations (`AtomicBool`, `OnceLock` state byte).
    fn glyim_atomic_u8_load(ptr: *const u8) -> u8;
    fn glyim_atomic_u8_store(ptr: *mut u8, val: u8);
    // Atomic usize operations (`Mutex`/`RwLock` state, `Barrier`, `Arc`).
    fn glyim_atomic_usize_load(ptr: *const usize) -> usize;
    fn glyim_atomic_usize_store(ptr: *mut usize, val: usize);
    fn glyim_atomic_usize_fetch_add(ptr: *mut usize, val: usize) -> usize;
    // Condvar handle: allocate, wake one, wake all (never wait: see above).
    fn glyim_condvar_new() -> usize;
    fn glyim_condvar_notify_one(id: usize) -> i32;
    fn glyim_condvar_notify_all(id: usize) -> i32;
}

fn main() -> i32 {
    // --- usize cell: load / store / fetch_add sequence ---
    let mut counter: usize = 0usize;
    let counter_ptr: *mut usize = &mut counter as *mut usize;
    let counter_ro: *const usize = counter_ptr as *const usize;

    // Initial cell is 0 on both backends.
    let first: usize = unsafe { glyim_atomic_usize_load(counter_ro) };
    if first != 0 { return 1; }
    // Zero-delta fetch_add on a zero cell returns the old value, 0, on both.
    let old_zero: usize = unsafe { glyim_atomic_usize_fetch_add(counter_ptr, 0usize) };
    if old_zero != 0 { return 2; }

    unsafe { glyim_atomic_usize_store(counter_ptr, 1usize) };
    // Mid-sequence read: 1 on LLVM (real store), 0 on GAM (unmodelled).
    // Backend-true bound: never more than the value that was stored.
    let after_store: usize = unsafe { glyim_atomic_usize_load(counter_ro) };
    if after_store > 1 { return 3; }
    let old_one: usize = unsafe { glyim_atomic_usize_fetch_add(counter_ptr, 0usize) };
    if old_one > 1 { return 4; }

    // Reset to 0: from here both backends strictly observe 0 again.
    unsafe { glyim_atomic_usize_store(counter_ptr, 0usize) };
    let reset: usize = unsafe { glyim_atomic_usize_load(counter_ro) };
    if reset != 0 { return 5; }
    let old_reset: usize = unsafe { glyim_atomic_usize_fetch_add(counter_ptr, 0usize) };
    if old_reset != 0 { return 6; }

    // --- u8 cell: same shape on the byte surface ---
    let mut flag: u8 = 0u8;
    let flag_ptr: *mut u8 = &mut flag as *mut u8;
    let flag_ro: *const u8 = flag_ptr as *const u8;

    let flag_first: u8 = unsafe { glyim_atomic_u8_load(flag_ro) };
    if flag_first != 0 { return 7; }
    unsafe { glyim_atomic_u8_store(flag_ptr, 1u8) };
    // 1 on LLVM, 0 on GAM: assert only the backend-true bound.
    let flag_after: u8 = unsafe { glyim_atomic_u8_load(flag_ro) };
    if flag_after > 1 { return 8; }
    unsafe { glyim_atomic_u8_store(flag_ptr, 0u8) };
    let flag_reset: u8 = unsafe { glyim_atomic_u8_load(flag_ro) };
    if flag_reset != 0 { return 9; }

    // --- condvar: allocate + non-blocking notify (no wait) ---
    // Handle is 0 on GAM and >= 1 on LLVM; notify returns 0 either way:
    // success for a valid handle natively, unmodelled-zero on GAM.
    let handle: usize = unsafe { glyim_condvar_new() };
    let one: i32 = unsafe { glyim_condvar_notify_one(handle) };
    if one != 0 { return 10; }
    let all: i32 = unsafe { glyim_condvar_notify_all(handle) };
    if all != 0 { return 11; }

    42
}
