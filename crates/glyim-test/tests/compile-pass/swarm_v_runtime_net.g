// RUNTIME-FFI-NET positive fixture: the socket FFI family (14 symbols,
// all `glyim_net_*`) backing `.g`'s TCP/UDP wrappers is declared with its raw
// extern "C" signatures and every entry point is called once, so the whole
// surface type-checks on the GAM backend without linking or executing any OS
// call. Addresses are passed as `(ptr, len)` pairs plus a `u16` port, buffers
// as raw pointers, and source/out-parameters exactly as the runtime exports
// them.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-NET, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    // TCP: bind/accept/connect, address introspection, non-blocking toggle,
    // and stream read/write.
    fn glyim_net_tcp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_tcp_accept(fd: i32) -> i32;
    fn glyim_net_tcp_connect(addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_tcp_local_addr(fd: i32, buf: *mut u8, buf_len: usize) -> i32;
    fn glyim_net_tcp_peer_addr(fd: i32, buf: *mut u8, buf_len: usize) -> i32;
    fn glyim_net_tcp_set_nonblocking(fd: i32, nonblocking: i32) -> i32;
    fn glyim_net_tcp_read(fd: i32, buf: *mut u8, count: usize) -> isize;
    fn glyim_net_tcp_write(fd: i32, buf: *const u8, count: usize) -> isize;
    // UDP: bind/connect, datagram send/recv, and the addressed variants.
    fn glyim_net_udp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_udp_connect(fd: i32, addr: *const u8, addr_len: usize, port: u16) -> i32;
    fn glyim_net_udp_send(fd: i32, buf: *const u8, count: usize) -> isize;
    fn glyim_net_udp_recv(fd: i32, buf: *mut u8, count: usize) -> isize;
    fn glyim_net_udp_send_to(
        fd: i32,
        buf: *const u8,
        count: usize,
        dest_addr: *const u8,
        dest_addr_len: usize,
        dest_port: u16,
    ) -> isize;
    fn glyim_net_udp_recv_from(
        fd: i32,
        buf: *mut u8,
        count: usize,
        src_addr: *mut u8,
        src_addr_len: *mut usize,
        src_port: *mut u16,
    ) -> isize;
}

fn main() -> i32 {
    let host = "127.0.0.1";
    let host_len = host.len();
    let port: u16 = 0u16;
    let nonblocking_on: i32 = 1;

    // Buffers and out-parameters: the runtime writes through these pointers, so
    // zero-sized placeholder values type-check each signature without touching
    // real memory at run time.
    let mut byte: u8 = 0u8;
    let buf: *mut u8 = &mut byte as *mut u8;
    let buf_ro: *const u8 = buf as *const u8;
    let mut addr_len: usize = 0usize;
    let addr_len_ptr: *mut usize = &mut addr_len as *mut usize;
    let mut from_port: u16 = 0u16;
    let from_port_ptr: *mut u16 = &mut from_port as *mut u16;

    // TCP listener and stream handles.
    let listener: i32 = unsafe { glyim_net_tcp_bind(host.as_ptr(), host_len, port) };
    let stream: i32 = unsafe { glyim_net_tcp_accept(listener) };
    let peer: i32 = unsafe { glyim_net_tcp_connect(host.as_ptr(), host_len, port) };
    let local_addr: i32 = unsafe { glyim_net_tcp_local_addr(stream, buf, 16usize) };
    let peer_addr: i32 = unsafe { glyim_net_tcp_peer_addr(stream, buf, 16usize) };
    let nonblocking: i32 = unsafe { glyim_net_tcp_set_nonblocking(stream, nonblocking_on) };
    let read: isize = unsafe { glyim_net_tcp_read(stream, buf, 16usize) };
    let written: isize = unsafe { glyim_net_tcp_write(stream, buf_ro, 16usize) };

    // UDP socket handle.
    let socket: i32 = unsafe { glyim_net_udp_bind(host.as_ptr(), host_len, port) };
    let connected: i32 = unsafe { glyim_net_udp_connect(socket, host.as_ptr(), host_len, port) };
    let sent: isize = unsafe { glyim_net_udp_send(socket, buf_ro, 16usize) };
    let received: isize = unsafe { glyim_net_udp_recv(socket, buf, 16usize) };
    let sent_to: isize = unsafe {
        glyim_net_udp_send_to(socket, buf_ro, 16usize, host.as_ptr(), host_len, port)
    };
    let received_from: isize = unsafe {
        glyim_net_udp_recv_from(socket, buf, 16usize, buf, addr_len_ptr, from_port_ptr)
    };

    let tcp: i32 = listener + stream + peer + local_addr + peer_addr + nonblocking;
    let udp: i32 = socket + connected;
    let bytes: isize = read + written + sent + received + sent_to + received_from;
    let code: i32 = tcp + udp + (bytes as i32) + (addr_len as i32) + (from_port as i32);
    if code >= 0 { 42 } else { 1 }
}
