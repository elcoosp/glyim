// Pure `net` address surface: constructors and predicates for IPv4/IPv6 and
// socket addresses. No sockets or externs are touched.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-NET, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let v4 = Ipv4Addr::localhost();
    let unspec4 = Ipv4Addr::unspecified();
    let v6 = Ipv6Addr::localhost();
    let unspec6 = Ipv6Addr::unspecified();
    let addr = SocketAddrV4::new(v4, 8080);
    if v4.is_loopback()
        && !unspec4.is_loopback()
        && v4.octets()[0] == 127
        && v6.is_loopback()
        && !unspec6.is_loopback()
        && addr.port() == 8080
    {
        42
    } else {
        1
    }
}
