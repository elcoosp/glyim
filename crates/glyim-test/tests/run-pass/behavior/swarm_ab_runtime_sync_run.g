// RUNTIME-FFI-SYNC run-pass witness.
//
// The synchronisation runtime FFI surface (atomic u8/usize operations and the
// condvar handle) is declared with the same raw extern "C" signatures as the
// compile-pass companion (swarm_u_runtime_sync.g) and a few entry points are
// actually called. The GAM interpreter does not model this FFI, so an
// unmodelled extern call evaluates to a zero value (documented fidelity gap,
// KNOWN_GAPS §externs). Every call below therefore observes 0: the loaded
// byte, the fetch-add's old value, the condvar handle and the wait result are
// all zero. main asserts that observation and exits 5 when it holds, so the
// exit code is deterministic on the interpreter.
//@ mode: run-pass
//@ expect-exit: 5
//@ feature: RUNTIME-FFI-SYNC, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    // Atomic u8 operations (`AtomicBool`, `OnceLock` state byte).
    fn glyim_atomic_u8_load(ptr: *const u8) -> u8;
    fn glyim_atomic_u8_store(ptr: *mut u8, val: u8);
    // Atomic usize operations (`Mutex`/`RwLock` state, `Barrier`, `Arc`).
    fn glyim_atomic_usize_fetch_add(ptr: *mut usize, val: usize) -> usize;
    // Condvar handle: allocate, block.
    fn glyim_condvar_new() -> usize;
    fn glyim_condvar_wait(id: usize) -> i32;
}

fn main() -> i32 {
    let mut flag: u8 = 0u8;
    let mut counter: usize = 0usize;
    let flag_ptr: *mut u8 = &mut flag as *mut u8;
    let flag_ro: *const u8 = flag_ptr as *const u8;
    let counter_ptr: *mut usize = &mut counter as *mut usize;

    let loaded: u8 = unsafe { glyim_atomic_u8_load(flag_ro) };
    unsafe { glyim_atomic_u8_store(flag_ptr, 1u8) };
    let added: usize = unsafe { glyim_atomic_usize_fetch_add(counter_ptr, 2usize) };
    let handle: usize = unsafe { glyim_condvar_new() };
    let waited: i32 = unsafe { glyim_condvar_wait(handle) };

    // Unmodelled externs yield zero on the interpreter, so every observed
    // value is 0 and their sum is 0. Assert exactly that; 5 is the deterministic
    // pass exit, 1 fails if the interpreter ever starts modelling these calls.
    let observed: i32 = (loaded as i32) + (added as i32) + (handle as i32) + waited;
    if observed == 0 { 5 } else { 1 }
}
