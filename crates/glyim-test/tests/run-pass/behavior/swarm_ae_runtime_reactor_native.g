// RUNTIME-FFI-REACTOR native (LLVM) run-pass witness.
//
// The reactor FFI returns a fresh non-zero registration token for each
// register call (tokens are monotonic) and accepts deregistration. The GAM
// interpreter substitutes zero for these externs, so the fixture declares
// `//@ backends: llvm` only.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-REACTOR, TOOL-TEST-RUN-PASS
//@ backends: llvm
extern "C" {
    fn glyim_reactor_register(fd: i32, interest: u32, thread_id: usize) -> usize;
    fn glyim_reactor_deregister(token: usize);
}

fn main() -> i32 {
    // Interest masks: 1=READ, 2=WRITE, 3=BOTH. An invalid fd still yields a
    // registration token; the reactor thread discards the failed registration.
    let read_token: usize = unsafe { glyim_reactor_register(-1, 1u32, 0usize) };
    if read_token == 0usize { return 1; }
    let write_token: usize = unsafe { glyim_reactor_register(-1, 2u32, 0usize) };
    if write_token <= read_token { return 2; }
    unsafe {
        glyim_reactor_deregister(read_token);
        glyim_reactor_deregister(write_token);
    }
    let both_token: usize = unsafe { glyim_reactor_register(-1, 3u32, 0usize) };
    if both_token <= write_token { return 3; }
    unsafe { glyim_reactor_deregister(both_token) };
    42
}
