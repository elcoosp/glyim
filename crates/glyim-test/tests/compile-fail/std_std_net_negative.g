// Compile-fail rung (L2) for STD-STD-NET: `SocketAddrV4::new` takes an
// `Ipv4Addr` and a `u16` port, so an integer address argument is a hard
// type error. Final-line annotation because `--with-stdlib` shifts line
// numbers.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-STD-NET, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let a = SocketAddrV4::new(42, 8080u16); a.port() as i32 } //~ ERROR mismatched types