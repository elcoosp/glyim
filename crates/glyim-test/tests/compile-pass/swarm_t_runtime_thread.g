// RUNTIME-FFI-THREAD positive fixture: the thread spawn/join FFI family is
// declared with its C signatures and every entry point is called once, so the
// whole surface type-checks on the GAM backend without linking or running.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-THREAD, TOOL-TEST-COMPILE-PASS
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

// Callback handed to the spawn family: a plain `.g` fn is ABI-compatible with
// the C callback type, exactly as the stdlib's own `thread.g` trampoline is.
fn worker(_arg: *mut u8) {}

fn main() -> i32 {
    let payload: *mut u8 = 0usize as *mut u8;
    let name = "swarm-thread";
    let plain = unsafe { glyim_thread_spawn(worker, payload) };
    let named =
        unsafe { glyim_thread_spawn_named(name.as_ptr(), name.len(), 0usize, worker, payload) };
    unsafe {
        glyim_thread_unpark(plain);
        glyim_thread_unpark(named);
        glyim_thread_yield();
        glyim_thread_sleep(0u64, 1u32);
        glyim_thread_park_timeout(0u64, 1u32);
        glyim_thread_park();
    }
    let current = unsafe { glyim_thread_current_id() };
    let parallelism = unsafe { glyim_thread_available_parallelism() };
    let joined = unsafe { glyim_thread_join(plain) } + unsafe { glyim_thread_join(named) };
    if joined == 0 && current != 0 && parallelism >= 1 { 42 } else { 1 }
}
