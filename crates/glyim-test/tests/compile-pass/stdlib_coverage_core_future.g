// RG-21 stdlib item coverage: core::future public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-FUTURE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_waker(_w: Waker) {}
fn main() -> i32 {
    0
}
