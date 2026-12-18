// Type-qualified trait associated functions (`Type::method`) resolve
// through the impl dispatch table: i32::default() is 0 and
// bool::default() is false. Returns 42 only if both hold.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-DEFAULT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let n: i32 = i32::default();
    if n != 0 { return 1; }
    let b: bool = bool::default();
    if b { return 2; }
    42
}
