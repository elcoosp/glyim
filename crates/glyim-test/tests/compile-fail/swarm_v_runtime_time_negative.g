// RUNTIME-FFI-TIME negative fixture: the clock/time FFI family takes no
// arguments and returns u64. Passing an argument to a zero-argument extern
// fn, or binding its u64 result to a bool, is a hard type error at the call
// site -- never a silently miscompiled clock read.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-TIME, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_time_now() -> u64;
    fn glyim_time_now_nanos() -> u64;
    fn glyim_time_now_secs() -> u64;
    fn glyim_time_system_nanos() -> u64;
    fn glyim_time_system_secs() -> u64;
}
fn main() -> i32 {
    let flag: bool = true;
    let now: u64 = unsafe { glyim_time_now(flag) }; //~ ERROR this function takes 0 argument(s) but 1 were supplied
    let secs: bool = unsafe { glyim_time_now_secs() }; //~ ERROR mismatched types: u64 vs bool
    let total: u64 = now + unsafe { glyim_time_system_nanos() };
    if secs { return 1; }
    total as i32
}
