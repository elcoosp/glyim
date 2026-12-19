// The net module is part of the assembled stdlib (with thread): the
// address types resolve and construct. Socket execution is not claimed
// (TcpListener::bind reaches an unmodeled runtime hook on GAM).
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-NET, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let a = net::Ipv4Addr::localhost();
    let _ = a;
    42
}
