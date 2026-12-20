// RUNTIME-FFI-NET negative fixture: the socket FFI family (14 symbols, all
// `glyim_net_*`) is declared with its raw extern "C" signatures (the same
// surface as the compile-pass companion swarm_v_runtime_net.g), then one entry
// point is called with the wrong argument count: glyim_net_tcp_bind declares
// three parameters (addr, addr_len, port) and is called with two. The arity
// guard in typeck is the part of the FFI call check that currently rejects
// programs, so it is the honest witness here; a wrong *type* alone (an i32
// where a *const u8 is declared) is not diagnosed yet.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-NET, TOOL-TEST-COMPILE-FAIL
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
    // glyim_net_tcp_bind declares three parameters (addr, addr_len, port);
    // the port is omitted here.
    let rc: i32 = unsafe { glyim_net_tcp_bind(host.as_ptr(), host_len) }; //~ ERROR this function takes 3 argument(s) but 2 were supplied
    rc
}
