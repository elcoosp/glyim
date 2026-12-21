//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-THREAD, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
// RUNTIME-FFI-THREAD run-pass witness (backend-agnostic, LLVM + GAM).
//
// Intent: prove the non-blocking thread-runtime FFI entry points declared in
// the compile-pass companion (swarm_t_runtime_thread.g) can actually be
// called at run time and return control to the caller on *both* backends.
//
// Only non-blocking, spawn-free entry points are called here:
//   - glyim_thread_yield():                  no args, no return value
//   - glyim_thread_current_id():             -> usize
//   - glyim_thread_available_parallelism():  -> usize
// No thread is spawned, parked, slept or joined, so nothing can block.
//
// Backend differences deliberately NOT asserted:
//   - Natively (LLVM), available_parallelism() reports the host CPU count
//     (>= 1) and current_id() is a real (non-zero) thread id.
//   - On the GAM interpreter these externs are unmodelled and evaluate to
//     the zero value (documented fidelity gap, KNOWN_GAPS §externs), so
//     available_parallelism() == 0 and current_id() == 0 there.
// Asserting either numeric fact (>= 1, != 0, == 0) would therefore pass on
// one backend and fail on the other. The only fact true on both is
// *completion*: every call returns. So main calls all three, uses the
// returned values only in tautologies (x == x, true for every usize on
// either backend), and exits 42 iff control reached that point. Reaching
// the exit at all is the assertion; 1 is reserved for a tautology somehow
// failing, which would indicate a malformed return value.
extern "C" {
    fn glyim_thread_yield();
    fn glyim_thread_current_id() -> usize;
    fn glyim_thread_available_parallelism() -> usize;
}

fn main() -> i32 {
    unsafe { glyim_thread_yield() };
    let current: usize = unsafe { glyim_thread_current_id() };
    let parallelism: usize = unsafe { glyim_thread_available_parallelism() };
    unsafe { glyim_thread_yield() };

    // Assert nothing numeric about `current`/`parallelism`: their values
    // legitimately differ between backends (see header). `x == x` merely
    // keeps both results live/observed and holds for any usize.
    if current == current && parallelism == parallelism { 42 } else { 1 }
}
