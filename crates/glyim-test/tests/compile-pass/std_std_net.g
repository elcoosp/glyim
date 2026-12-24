// Compile-pass rung (L1/L2) for STD-STD-NET: the pure `net` address surface
// (IPv4/IPv6 constructors and predicates plus socket addresses) type-checks
// with the assembled stdlib.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-NET, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let v4 = Ipv4Addr::localhost();
    let v6 = Ipv6Addr::localhost();
    let addr = SocketAddrV4::new(v4, 8080);
    let addr6 = SocketAddrV6::new(v6, 8080, 0, 0);
    if v4.is_loopback() && v6.is_loopback() && addr.port() == 8080 && addr6.port() == 8080 {
        42
    } else {
        1
    }
}
