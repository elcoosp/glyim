// RUNTIME-FFI-REACTOR negative fixture: the async reactor FFI hooks
// `glyim_reactor_register` and `glyim_reactor_deregister` are declared with
// their C signatures, then called through arguments the surface does not
// accept: a bool where the i32 fd is expected, a string where the u32 interest
// mask is expected, and an extra argument to the one-argument deregister.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-REACTOR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_reactor_register(fd: i32, interest: u32, thread_id: usize) -> usize;
    fn glyim_reactor_deregister(token: usize);
}

fn main() -> i32 {
    let thread_id: usize = 0usize;
    // `fd` is an i32 descriptor, not a bool.
    let a: usize = unsafe { glyim_reactor_register(true, 1u32, thread_id) }; //~ ERROR mismatched types
    // `interest` is the u32 mask (1=READ, 2=WRITE, 3=BOTH), not a string.
    let b: usize = unsafe { glyim_reactor_register(0i32, "read", thread_id) }; //~ ERROR mismatched types
    // `glyim_reactor_deregister` takes exactly one usize token.
    unsafe { glyim_reactor_deregister(a, b) }; //~ ERROR this function takes 1 argument
    0
}
