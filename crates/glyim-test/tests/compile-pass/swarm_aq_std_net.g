// Compile-pass rung (L1) for the assembled net module.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-NET, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = net::Ipv4Addr::localhost();
    let _ = a;
    42
}
