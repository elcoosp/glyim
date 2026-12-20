// RUNTIME-FFI-TIME run-pass witness.
//
// The clock/time runtime FFI family is declared with the same raw extern "C"
// signatures as the compile-pass companion (swarm_t_runtime_time.g) and every
// entry point is actually called. The GAM interpreter does not model this FFI,
// so an unmodelled extern call evaluates to a zero value (documented fidelity
// gap, KNOWN_GAPS §externs). Each clock read below therefore observes 0: the
// monotonic and wall-clock values are all zero. main asserts exactly that
// observation and exits 11 when it holds, so the exit code is deterministic on
// the interpreter; it exits 1 if the interpreter ever starts modelling the
// clock (which would make this witness non-deterministic and need rewriting).
//@ mode: run-pass
//@ expect-exit: 11
//@ feature: RUNTIME-FFI-TIME, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    // Monotonic clock: opaque instant, nanoseconds and whole seconds.
    fn glyim_time_now() -> u64;
    fn glyim_time_now_nanos() -> u64;
    fn glyim_time_now_secs() -> u64;
    // Wall clock (system time): nanoseconds and whole seconds.
    fn glyim_time_system_nanos() -> u64;
    fn glyim_time_system_secs() -> u64;
}

fn monotonic_total() -> u64 {
    unsafe { glyim_time_now() + glyim_time_now_nanos() + glyim_time_now_secs() }
}

fn wall_clock_nanos() -> u64 {
    unsafe { glyim_time_system_secs() * 1_000_000_000u64 + glyim_time_system_nanos() }
}

fn main() -> i32 {
    let monotonic: u64 = monotonic_total();
    let wall: u64 = wall_clock_nanos();

    // Unmodelled externs yield zero on the interpreter, so both aggregates are
    // 0. Assert exactly that; 11 is the deterministic pass exit.
    if monotonic == 0u64 && wall == 0u64 { 11 } else { 1 }
}
