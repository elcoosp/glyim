// RUNTIME-FFI-CONDVAR negative fixture: the condition-variable FFI surface
// (`glyim_condvar_new`, `glyim_condvar_wait`, `glyim_condvar_notify_one`,
// `glyim_condvar_notify_all`) is declared with its raw extern "C" signatures,
// then called with the wrong argument types / count. The id parameter is a
// `usize`; a scalar of another type or an extra argument is a hard type error.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-CONDVAR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_condvar_new() -> usize;
    fn glyim_condvar_wait(id: usize) -> i32;
    fn glyim_condvar_notify_one(id: usize) -> i32;
    fn glyim_condvar_notify_all(id: usize) -> i32;
}

fn main() -> i32 {
    let id: usize = unsafe { glyim_condvar_new() };
    // glyim_condvar_wait wants a usize id, not a bool.
    let waited: i32 = unsafe { glyim_condvar_wait(true) }; //~ ERROR mismatched types
    // glyim_condvar_notify_one takes exactly one usize id argument.
    let one: i32 = unsafe { glyim_condvar_notify_one(id, id) }; //~ ERROR this function takes 1 argument
    waited + one
}
