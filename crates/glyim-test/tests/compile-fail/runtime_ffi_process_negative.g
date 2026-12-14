// Negative for RUNTIME-FFI-PROCESS: the extern abort entry takes no
// arguments, so passing one is a hard type error.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-PROCESS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn boom() -> ! {
    extern "C" { fn glyim_process_abort() -> !; }
    unsafe { glyim_process_abort(1) } //~ ERROR takes 0 argument(s)
}
fn main() -> i32 { boom() }
