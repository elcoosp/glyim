// RUNTIME-FFI-TIME positive fixture: the clock/time FFI family is declared
// with its raw signatures and exercised through type checking, so the time
// surface compiles on the GAM backend without linking or execution.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-TIME, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    fn glyim_time_now() -> u64;
    fn glyim_time_now_nanos() -> u64;
    fn glyim_time_now_secs() -> u64;
    fn glyim_time_system_nanos() -> u64;
    fn glyim_time_system_secs() -> u64;
}
fn monotonic_nanos() -> u64 {
    unsafe { glyim_time_now() + glyim_time_now_nanos() }
}
fn monotonic_secs() -> u64 {
    unsafe { glyim_time_now_secs() }
}
fn wall_clock_nanos() -> u64 {
    unsafe { glyim_time_system_secs() * 1_000_000_000u64 + glyim_time_system_nanos() }
}
fn main() -> i32 {
    let elapsed_nanos = monotonic_nanos();
    let elapsed_secs = monotonic_secs();
    let wall_nanos = wall_clock_nanos();
    let total: u64 = elapsed_nanos + elapsed_secs + wall_nanos;
    if total == 0u64 { return 1; }
    42
}
