// RG-21 stdlib item coverage: core::marker public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-MARKER, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_sized<T: Sized>(_x: T) {}
fn probe_phantom_pinned(_x: PhantomPinned) {}
fn main() -> i32 {
    0
}
