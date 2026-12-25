// RG-21 stdlib item coverage: core::hint public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-HINT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_spin_loop() { spin_loop(); }
fn main() -> i32 {
    0
}
