// Negative for RUNTIME-FFI-THREAD: the thread spawn/join FFI family is
// declared with its exact C signatures, then entry points are called with the
// wrong argument types, which must be rejected at the FFI call site.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-THREAD, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_thread_spawn(f: extern "C" fn(*mut u8), arg: *mut u8) -> usize;
    fn glyim_thread_spawn_named(
        name: *const u8,
        name_len: usize,
        stack_size: usize,
        f: extern "C" fn(*mut u8),
        arg: *mut u8,
    ) -> usize;
    fn glyim_thread_join(handle: usize) -> i32;
    fn glyim_thread_yield();
    fn glyim_thread_sleep(secs: u64, nanos: u32);
    fn glyim_thread_park();
    fn glyim_thread_park_timeout(secs: u64, nanos: u32);
    fn glyim_thread_unpark(handle: usize);
    fn glyim_thread_current_id() -> usize;
    fn glyim_thread_available_parallelism() -> usize;
}

fn worker(_arg: *mut u8) {}

fn main() -> i32 {
    // `spawn`'s second parameter is `arg: *mut u8`, not an integer.
    unsafe { glyim_thread_spawn(worker, 42) }; //~ ERROR mismatched types
    // `join` takes a `usize` handle, not a byte slice.
    let joined = unsafe { glyim_thread_join("swarm") }; //~ ERROR mismatched types
    joined
}
