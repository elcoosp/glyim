// RUNTIME-FFI-NET run-pass witness.
//
// The socket FFI family is declared with its raw extern "C" signatures and a
// few entry points are actually called. The GAM interpreter does not model
// sockets, so every unmodeled extern call evaluates to a zero value
// (documented fidelity gap, KNOWN_GAPS §externs): the returned fd/status
// integers are 0 and the byte count is 0.
//
// We therefore assert the deterministic consequence of that substitution
// instead of real network behavior: all five observed results are 0, so main
// exits with 23. No listener is opened and no datagram is sent.
//@ mode: run-pass
//@ expect-exit: 23
//@ feature: RUNTIME-FFI-NET, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    // TCP: bind a listener, accept a stream, toggle non-blocking mode.
    fn glyim_net_tcp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_tcp_accept(fd: i32) -> i32;
    fn glyim_net_tcp_set_nonblocking(fd: i32, nonblocking: i32) -> i32;
    // UDP: bind a socket and send a datagram.
    fn glyim_net_udp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_udp_send(fd: i32, buf: *const u8, count: usize) -> isize;
}

fn main() -> i32 {
    let host = "127.0.0.1";
    let host_len = host.len();
    let port: u16 = 0u16;
    let nonblocking_on: i32 = 1;

    let mut byte: u8 = 0u8;
    let buf: *mut u8 = &mut byte as *mut u8;
    let buf_ro: *const u8 = buf as *const u8;

    let listener: i32 = unsafe { glyim_net_tcp_bind(host.as_ptr(), host_len, port) };
    let stream: i32 = unsafe { glyim_net_tcp_accept(listener) };
    let nonblocking: i32 = unsafe { glyim_net_tcp_set_nonblocking(stream, nonblocking_on) };
    let socket: i32 = unsafe { glyim_net_udp_bind(host.as_ptr(), host_len, port) };
    let sent: isize = unsafe { glyim_net_udp_send(socket, buf_ro, 8usize) };

    // Unmodeled externs evaluate to zero on the interpreter, so every observed
    // result is zero. Assert exactly that; the pass case exits with 23.
    if listener == 0 && stream == 0 && nonblocking == 0 && socket == 0 && sent == 0 {
        23
    } else {
        1
    }
}
