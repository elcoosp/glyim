// RG-21 stdlib item coverage: std::task public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-TASK, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_reactor(_r: Reactor) {}
fn probe_sleep(_s: Sleep) {}
fn main() -> i32 {
    0
}
