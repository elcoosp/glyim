// RUNTIME-FFI-THREAD run-pass witness.
//
// The thread spawn/join FFI family is declared with the same raw extern "C"
// signatures as the compile-pass companion (swarm_t_runtime_thread.g) and a
// few entry points are actually called. The GAM interpreter does not model
// thread state, so an unmodelled extern call evaluates to a zero value
// (documented fidelity gap, KNOWN_GAPS §externs): spawn returns handle 0, join
// returns 0, and current_id / available_parallelism both read 0. Every call
// below therefore observes 0. main asserts exactly that observation and exits
// 7 when it holds, so the exit code is deterministic on the interpreter.
//@ mode: run-pass
//@ expect-exit: 7
//@ feature: RUNTIME-FFI-THREAD, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_thread_spawn(f: extern "C" fn(*mut u8), arg: *mut u8) -> usize;
    fn glyim_thread_join(handle: usize) -> i32;
    fn glyim_thread_yield();
    fn glyim_thread_current_id() -> usize;
    fn glyim_thread_available_parallelism() -> usize;
}

// Callback handed to spawn: a plain `.g` fn is ABI-compatible with the C
// callback type, exactly as the stdlib's own `thread.g` trampoline is.
fn worker(_arg: *mut u8) {}

fn main() -> i32 {
    let payload: *mut u8 = 0usize as *mut u8;

    // Each thread extern is unmodelled on the interpreter and reads 0; a
    // distinct failure code per check keeps a mismatch diagnosable.
    let handle: usize = unsafe { glyim_thread_spawn(worker, payload) };
    if handle != 0 { return 1; }
    let joined: i32 = unsafe { glyim_thread_join(handle) };
    if joined != 0 { return 2; }
    unsafe { glyim_thread_yield() };
    let current: usize = unsafe { glyim_thread_current_id() };
    if current != 0 { return 3; }
    let parallelism: usize = unsafe { glyim_thread_available_parallelism() };
    if parallelism != 0 { return 4; }
    7
}
