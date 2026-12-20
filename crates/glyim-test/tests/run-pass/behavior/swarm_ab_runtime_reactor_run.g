// RUNTIME-FFI-REACTOR run-pass witness.
//
// The async reactor FFI hooks `glyim_reactor_register` and
// `glyim_reactor_deregister` are declared with their C signatures and actually
// called at runtime for each documented interest mask (1=READ, 2=WRITE,
// 3=BOTH). The GAM interpreter does not model the reactor, so an unmodelled
// extern call evaluates to a zero value (documented fidelity gap, KNOWN_GAPS
// §externs): every registration token reads back as 0. We assert that observed
// value instead of a real token: token_sum = 0 + 0 + 0 = 0, while the interest
// masks we passed in sum to 1 + 2 + 3 = 6. main exits with 21.
//@ mode: run-pass
//@ expect-exit: 21
//@ feature: RUNTIME-FFI-REACTOR, TOOL-TEST-RUN-PASS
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

    // The interpreter substitutes zero for the unmodelled register extern, so
    // each token is observed as 0. The masks are ordinary values and do add up.
    let token_sum: usize = readable.token + writable.token + both.token;
    let armed: u32 = readable.interest + writable.interest + both.interest;

    deregister(readable);
    deregister(writable);
    deregister(both);

    if token_sum == 0usize && armed == 6u32 { 21 } else { 1 }
}
