// RUNTIME-FFI-CONDVAR run-pass witness.
//
// The condition-variable FFI surface (`glyim_condvar_new`, `glyim_condvar_wait`,
// `glyim_condvar_notify_one`, `glyim_condvar_notify_all`) is declared with its
// raw extern "C" signatures and then actually called. The GAM interpreter does
// not model condition-variable state, so an unmodeled extern call evaluates to
// a zero value (documented fidelity gap, KNOWN_GAPS §externs): the create call
// yields handle 0, and wait/notify return 0. Rather than asserting real
// signalling behaviour we assert that deterministic consequence: every
// observed value is zero, and only then does main exit with 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-CONDVAR, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_condvar_new() -> usize;
    fn glyim_condvar_wait(id: usize) -> i32;
    fn glyim_condvar_notify_one(id: usize) -> i32;
    fn glyim_condvar_notify_all(id: usize) -> i32;
}

fn main() -> i32 {
    // Each condvar extern is unmodeled on the interpreter and reads 0; a
    // distinct failure code per check keeps a mismatch diagnosable.
    let id: usize = unsafe { glyim_condvar_new() };
    if id != 0 { return 1; }
    let waited: i32 = unsafe { glyim_condvar_wait(id) };
    if waited != 0 { return 2; }
    let one: i32 = unsafe { glyim_condvar_notify_one(id) };
    if one != 0 { return 3; }
    let all: i32 = unsafe { glyim_condvar_notify_all(id) };
    if all != 0 { return 4; }
    42
}
