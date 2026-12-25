// RG-21 stdlib item coverage: core::cell public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CELL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_ref(_r: Ref<i32>) {}
fn probe_ref_mut(_r: RefMut<i32>) {}
fn probe_ref_cell(_c: RefCell<i32>) {}
fn main() -> i32 {
    0
}
