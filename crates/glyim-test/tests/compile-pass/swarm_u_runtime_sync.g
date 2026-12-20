// RUNTIME-FFI-SYNC positive fixture: the synchronisation runtime FFI surface
// that backs `.g`'s `std::sync` primitives is declared with its raw extern "C"
// signatures and every entry point is called once, so the whole surface
// type-checks on the GAM backend without linking or executing.
//
// `std::sync`'s `Mutex`/`RwLock`/`OnceLock`/`Barrier`/`Arc` wrappers are built
// on the atomic family below (a spin lock over atomics), and `Condvar` on the
// runtime condvar handle. RUNTIME-FFI-SYNC claims no mutex/rwlock symbols yet
// (the registry notes the family stays unbacked until they land), so this
// fixture pins the declared sync surface the type checker must accept.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-SYNC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    // Atomic u8 operations (`AtomicBool`, `OnceLock` state byte).
    fn glyim_atomic_u8_load(ptr: *const u8) -> u8;
    fn glyim_atomic_u8_store(ptr: *mut u8, val: u8);
    fn glyim_atomic_u8_cas(ptr: *mut u8, expected: u8, new: u8) -> u8;
    fn glyim_atomic_u8_fetch_and(ptr: *mut u8, val: u8) -> u8;
    fn glyim_atomic_u8_fetch_or(ptr: *mut u8, val: u8) -> u8;
    // Atomic usize operations (`Mutex`/`RwLock` state, `Barrier`, `Arc`).
    fn glyim_atomic_usize_load(ptr: *const usize) -> usize;
    fn glyim_atomic_usize_store(ptr: *mut usize, val: usize);
    fn glyim_atomic_usize_cas(ptr: *mut usize, expected: usize, new: usize) -> usize;
    fn glyim_atomic_usize_fetch_add(ptr: *mut usize, val: usize) -> usize;
    fn glyim_atomic_usize_fetch_sub(ptr: *mut usize, val: usize) -> usize;
    // Condvar handle: allocate, block, wake one, wake all.
    fn glyim_condvar_new() -> usize;
    fn glyim_condvar_wait(id: usize) -> i32;
    fn glyim_condvar_notify_one(id: usize) -> i32;
    fn glyim_condvar_notify_all(id: usize) -> i32;
}

// Each helper mirrors the shape of a `.g` stdlib wrapper: a safe fn that
// enters `unsafe` exactly at the FFI boundary and returns the C signature's
// type unchanged.

fn u8_load(ptr: *const u8) -> u8 {
    unsafe { glyim_atomic_u8_load(ptr) }
}

fn u8_store(ptr: *mut u8, val: u8) {
    unsafe { glyim_atomic_u8_store(ptr, val) }
}

fn u8_cas(ptr: *mut u8, expected: u8, new: u8) -> u8 {
    unsafe { glyim_atomic_u8_cas(ptr, expected, new) }
}

fn u8_fetch_and(ptr: *mut u8, val: u8) -> u8 {
    unsafe { glyim_atomic_u8_fetch_and(ptr, val) }
}

fn u8_fetch_or(ptr: *mut u8, val: u8) -> u8 {
    unsafe { glyim_atomic_u8_fetch_or(ptr, val) }
}

fn usize_load(ptr: *const usize) -> usize {
    unsafe { glyim_atomic_usize_load(ptr) }
}

fn usize_store(ptr: *mut usize, val: usize) {
    unsafe { glyim_atomic_usize_store(ptr, val) }
}

fn usize_cas(ptr: *mut usize, expected: usize, new: usize) -> usize {
    unsafe { glyim_atomic_usize_cas(ptr, expected, new) }
}

fn usize_fetch_add(ptr: *mut usize, val: usize) -> usize {
    unsafe { glyim_atomic_usize_fetch_add(ptr, val) }
}

fn usize_fetch_sub(ptr: *mut usize, val: usize) -> usize {
    unsafe { glyim_atomic_usize_fetch_sub(ptr, val) }
}

fn condvar_new() -> usize {
    unsafe { glyim_condvar_new() }
}

fn condvar_wait(id: usize) -> i32 {
    unsafe { glyim_condvar_wait(id) }
}

fn condvar_notify_one(id: usize) -> i32 {
    unsafe { glyim_condvar_notify_one(id) }
}

fn condvar_notify_all(id: usize) -> i32 {
    unsafe { glyim_condvar_notify_all(id) }
}

fn main() -> i32 {
    let mut flag: u8 = 0u8;
    let mut counter: usize = 0usize;
    let flag_ptr: *mut u8 = &mut flag as *mut u8;
    let flag_ro: *const u8 = flag_ptr as *const u8;
    let counter_ptr: *mut usize = &mut counter as *mut usize;
    let counter_ro: *const usize = counter_ptr as *const usize;

    let loaded_u8: u8 = u8_load(flag_ro);
    u8_store(flag_ptr, 1u8);
    let swapped_u8: u8 = u8_cas(flag_ptr, 1u8, 0u8);
    let anded_u8: u8 = u8_fetch_and(flag_ptr, 15u8);
    let ored_u8: u8 = u8_fetch_or(flag_ptr, 1u8);

    let loaded_usize: usize = usize_load(counter_ro);
    usize_store(counter_ptr, 7usize);
    let swapped_usize: usize = usize_cas(counter_ptr, 7usize, 9usize);
    let added: usize = usize_fetch_add(counter_ptr, 2usize);
    let subtracted: usize = usize_fetch_sub(counter_ptr, 1usize);

    let condvar: usize = condvar_new();
    let waited: i32 = condvar_wait(condvar);
    let woken_one: i32 = condvar_notify_one(condvar);
    let woken_all: i32 = condvar_notify_all(condvar);

    let bytes: u8 = loaded_u8 + swapped_u8 + anded_u8 + ored_u8;
    let words: usize = loaded_usize + swapped_usize + added + subtracted + condvar;
    let signals: i32 = waited + woken_one + woken_all;
    let code: i32 = signals + (words as i32) + (bytes as i32);
    if code >= 0 { 42 } else { 1 }
}
