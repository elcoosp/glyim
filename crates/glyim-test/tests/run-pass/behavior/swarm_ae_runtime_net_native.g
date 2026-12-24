// RUNTIME-FFI-NET native (LLVM) run-pass witness.
//
// Exercises the real socket FFI against glyim-runtime: a loopback TCP
// listener binds on an ephemeral port and reports its address, invalid
// descriptors are rejected with -1, and a UDP socket binds, connects and
// sends a datagram. The GAM interpreter substitutes zero for these externs,
// so the fixture declares `//@ backends: llvm` only.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: RUNTIME-FFI-NET, TOOL-TEST-RUN-PASS
//@ backends: llvm
extern "C" {
    fn glyim_net_tcp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_tcp_local_addr(fd: i32, buf: *mut u8, buf_len: usize) -> i32;
    fn glyim_net_tcp_set_nonblocking(fd: i32, nonblocking: i32) -> i32;
    fn glyim_net_tcp_read(fd: i32, buf: *mut u8, count: usize) -> isize;
    fn glyim_net_tcp_write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn glyim_net_udp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_udp_connect(fd: i32, addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_udp_send(fd: i32, buf: *const u8, count: usize) -> isize;
}

fn main() -> i32 {
    let host = "127.0.0.1";
    let host_len = host.len();

    // Bind a TCP listener on an ephemeral loopback port.
    let listener: i32 = unsafe { glyim_net_tcp_bind(host.as_ptr(), host_len, 0u16) };
    if listener <= 0 { return 1; }

    // The bound address formats as "127.0.0.1:<port>".
    let mut addr_buf: Vec<u8> = Vec::with_capacity(64);
    let n: i32 = unsafe { glyim_net_tcp_local_addr(listener, addr_buf.as_mut_ptr(), 64usize) };
    if n <= 0 { return 2; }

    // Invalid descriptors are rejected: nonblocking toggle, read and write.
    if unsafe { glyim_net_tcp_set_nonblocking(999999, 1) } != -1 { return 3; }
    if unsafe { glyim_net_tcp_read(999999, addr_buf.as_mut_ptr(), 1usize) } != -1 { return 4; }
    let msg = "x";
    if unsafe { glyim_net_tcp_write(999999, msg.as_ptr(), 1usize) } != -1 { return 5; }

    // A UDP socket binds, connects to a loopback port and sends one byte.
    let sock: i32 = unsafe { glyim_net_udp_bind(host.as_ptr(), host_len, 0u16) };
    if sock <= 0 { return 6; }
    if unsafe { glyim_net_udp_connect(sock, host.as_ptr(), host_len, 9u16) } != 0 { return 7; }
    let sent: isize = unsafe { glyim_net_udp_send(sock, msg.as_ptr(), 1usize) };
    if sent != 1isize { return 8; }

    42
}
