// RUNTIME-FFI-SYNC negative fixture: the synchronisation runtime FFI surface
// that backs `.g`'s `std::sync` primitives is declared with the same raw
// extern "C" signatures as the compile-pass companion, then called with the
// wrong argument types and the wrong argument count. A `bool` where an atomic
// value word or a condvar handle is expected, or a missing operand, is a hard
// type error at the call site -- never a silently miscompiled sync primitive.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-SYNC, TOOL-TEST-COMPILE-FAIL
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

fn main() -> i32 {
    let mut flag: u8 = 0u8;
    let mut counter: usize = 0usize;
    let flag_ptr: *mut u8 = &mut flag as *mut u8;
    let counter_ptr: *mut usize = &mut counter as *mut usize;

    // glyim_atomic_u8_store wants the u8 value word, not a bool.
    unsafe { glyim_atomic_u8_store(flag_ptr, true) }; //~ ERROR mismatched types: u8 vs bool
    // glyim_atomic_usize_fetch_add wants a usize delta, not a bool.
    let added: usize = unsafe { glyim_atomic_usize_fetch_add(counter_ptr, true) }; //~ ERROR mismatched types: usize vs bool
    // glyim_condvar_wait wants the usize condvar handle, not a bool.
    let waited: i32 = unsafe { glyim_condvar_wait(true) }; //~ ERROR mismatched types: usize vs bool
    // glyim_atomic_u8_cas takes exactly three operands (ptr, expected, new).
    let swapped: u8 = unsafe { glyim_atomic_u8_cas(flag_ptr, 1u8) }; //~ ERROR this function takes 3 argument(s) but 2 were supplied
    // glyim_condvar_new takes no operands at all.
    let handle: usize = unsafe { glyim_condvar_new(1usize) }; //~ ERROR this function takes 0 argument(s) but 1 were supplied

    let code: i32 = waited + (swapped as i32) + (added as i32) + (handle as i32);
    if code >= 0 { 0 } else { 1 }
}
