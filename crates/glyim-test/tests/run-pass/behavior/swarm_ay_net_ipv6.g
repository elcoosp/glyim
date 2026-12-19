// Resolution rung for the assembled net module's IPv6 constructors:
// `Ipv6Addr::localhost`/`unspecified` and their predicates are pure, so the
// program also runs on the interpreter (20 + 22 = 42). LLVM is not listed:
// the --with-stdlib prelude fails codegen with an unsupported intrinsic.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-NET, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let a = net::Ipv6Addr::localhost();
    let b = net::Ipv6Addr::unspecified();
    let mut n = 0;
    if a.is_loopback() { n = n + 20; }
    if b.is_unspecified() { n = n + 22; }
    n
}
