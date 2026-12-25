// RG-21 stdlib item coverage: core::cmp public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CMP, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_eq<T: Eq>(_x: T) {}
fn probe_ord<T: Ord>(_x: T) {}
fn probe_partial_ord<T: PartialOrd>(_x: T) {}
fn probe_reverse(_x: Reverse<i32>) {}
fn main() -> i32 {
    0
}
