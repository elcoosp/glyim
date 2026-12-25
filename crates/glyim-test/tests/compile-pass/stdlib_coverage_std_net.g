// RG-21 stdlib item coverage: std::net public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-NET, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_ip_addr(_a: IpAddr) {}
fn probe_socket_addr(_a: SocketAddr) {}
fn probe_read_future(_f: ReadFuture) {}
fn probe_write_future(_f: WriteFuture) {}
fn probe_tcp_listener(_l: TcpListener) {}
fn probe_tcp_stream(_s: TcpStream) {}
fn probe_udp_socket(_s: UdpSocket) {}
fn probe_net_calls() {
    let _a = net::parse_ip_addr("127.0.0.1", 0, 9);
    let _b = net::parse_ip_addr_full("127.0.0.1");
    let _c = net::parse_ipv6_range("::1", 0, 3);
    let _d = net::parse_socket_addr("127.0.0.1:80");
    let _e = net::parse_u16_dec("80", 0, 2);
    let _f = net::parse_u16_hex("ff", 0, 2);
    let _g = net::parse_u8_dec("8", 0, 1);
    let _h = net::split_host_port("127.0.0.1:80");
}
fn main() -> i32 {
    0
}
