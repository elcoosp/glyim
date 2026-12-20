// RUNTIME-FFI-CONDVAR positive fixture: the condition-variable FFI surface
// (`glyim_condvar_new`, `glyim_condvar_wait`, `glyim_condvar_notify_one`,
// `glyim_condvar_notify_all`) is declared with its raw extern "C" signatures
// and exercised through type checking, so the surface compiles on the GAM
// backend without linking or execution.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-CONDVAR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    fn glyim_condvar_new() -> usize;
    fn glyim_condvar_wait(id: usize) -> i32;
    fn glyim_condvar_notify_one(id: usize) -> i32;
    fn glyim_condvar_notify_all(id: usize) -> i32;
}
fn wake_one(id: usize) -> i32 {
    unsafe { glyim_condvar_notify_one(id) }
}
fn wake_all(id: usize) -> i32 {
    unsafe { glyim_condvar_notify_all(id) }
}
fn wait_on(id: usize) -> i32 {
    unsafe { glyim_condvar_wait(id) }
}
fn main() -> i32 {
    let id: usize = unsafe { glyim_condvar_new() };
    let waited: i32 = wait_on(id);
    let one: i32 = wake_one(id);
    let all: i32 = wake_all(id);
    waited + one + all
}
