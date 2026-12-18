// Compile-pass rung (L1) for type-qualified trait associated fns.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-DEFAULT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let n: i32 = i32::default();
    if n != 0 { return 1; }
    let b: bool = bool::default();
    if b { return 2; }
    42
}
