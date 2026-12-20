// RUNTIME-FFI-REACTOR positive fixture: the async reactor FFI hooks
// `glyim_reactor_register` and `glyim_reactor_deregister` are declared with
// their C signatures and exercised for every documented interest mask
// (1=READ, 2=WRITE, 3=BOTH), so the surface type-checks on the GAM backend
// without linking or running.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-REACTOR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    fn glyim_reactor_register(fd: i32, interest: u32, thread_id: usize) -> usize;
    fn glyim_reactor_deregister(token: usize);
}

// A registered fd: the reactor token plus the interest it was armed for.
struct Registration {
    token: usize,
    interest: u32,
}

// `interest` is the mask documented on the entry point: 1=READ, 2=WRITE, 3=BOTH.
fn register(fd: i32, interest: u32, thread_id: usize) -> Registration {
    let token = unsafe { glyim_reactor_register(fd, interest, thread_id) };
    Registration { token, interest }
}

fn deregister(registration: Registration) {
    unsafe { glyim_reactor_deregister(registration.token) }
}

fn main() -> i32 {
    let thread_id: usize = 0usize;
    let readable: Registration = register(0i32, 1u32, thread_id);
    let writable: Registration = register(1i32, 2u32, thread_id);
    let both: Registration = register(2i32, 3u32, thread_id);
    let armed: u32 = readable.interest + writable.interest + both.interest;
    deregister(readable);
    deregister(writable);
    deregister(both);
    if armed == 6u32 { 42 } else { 1 }
}
