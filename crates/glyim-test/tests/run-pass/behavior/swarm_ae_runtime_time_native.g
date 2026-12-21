// RUNTIME-FFI-TIME backend-agnostic run-pass witness (native/LLVM + GAM).
//
// Declares the same raw time extern "C" surface as the compile-pass
// companion (swarm_t_runtime_time.g) and actually calls the monotonic
// pair on a real (non-GAM) execution path. Unlike the GAM-only witness
// (swarm_ac_runtime_time_run.g), which pins the interpreter's
// unmodelled-extern result of exactly 0, this fixture asserts only
// facts that are true on BOTH backends, so the same source passes under
// `gam` and `llvm`:
//
//   * GAM: externs are unmodelled and evaluate to 0, so every value
//     observed below is 0 and all relations hold trivially (0 >= 0,
//     0 <= 0 / 1e9). No non-zero assertion is made anywhere.
//   * LLVM/native: glyim_time_now_secs / glyim_time_now_nanos are the
//     *monotonic* clock (elapsed time since process start in the
//     runtime), not the wall clock. The wall-clock pair
//     (glyim_time_system_*) is deliberately not asserted on: system
//     time can step backwards, and glyim_time_system_nanos is only
//     the sub-second component, so ordering/relations there are not
//     backend-true.
//
// Assertions (both backend-true):
//   1. Monotonicity: the second glyim_time_now_nanos() reading is
//      >= the first. True for a monotonic elapsed clock; 0 >= 0 on GAM.
//   2. secs/nanos agreement: secs <= first_nanos / 1_000_000_000.
//      secs is read FIRST, so its timestamp is <= the nanos reading
//      that follows it; flooring a later monotonic instant can only
//      stay equal or grow, hence secs <= floor(nanos_first / 1e9)
//      even across a one-second boundary between the calls. Reading
//      secs last could race the boundary (secs = 1 while an earlier
//      nanos floor is still 0), which is why the order below matters.
//      On GAM this is 0 <= 0.
//
// Exit 42 is the pass code; 1/2 identify which relation broke.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-TIME, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
extern "C" {
    // Monotonic clock: opaque instant, nanoseconds and whole seconds
    // (elapsed since process start in the native runtime).
    fn glyim_time_now() -> u64;
    fn glyim_time_now_nanos() -> u64;
    fn glyim_time_now_secs() -> u64;
    // Wall clock (system time): declared for parity with
    // swarm_t_runtime_time.g, but intentionally not called/asserted
    // here -- wall-clock ordering is not guaranteed across backends.
    fn glyim_time_system_nanos() -> u64;
    fn glyim_time_system_secs() -> u64;
}

fn main() -> i32 {
    // Read secs first (see header note 2), then two monotonic
    // nanosecond readings in program order.
    let secs: u64 = unsafe { glyim_time_now_secs() };
    let nanos_first: u64 = unsafe { glyim_time_now_nanos() };
    let nanos_second: u64 = unsafe { glyim_time_now_nanos() };

    // 1. Monotonic elapsed clock never goes backwards (0 >= 0 on GAM).
    if nanos_second < nanos_first { return 1; }

    // 2. Whole seconds observed earlier cannot exceed the whole
    //    seconds contained in the later nanos reading (0 <= 0 on GAM).
    if secs > nanos_first / 1_000_000_000u64 { return 2; }

    42
}
