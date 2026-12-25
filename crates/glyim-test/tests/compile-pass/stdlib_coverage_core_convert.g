// RG-21 stdlib item coverage: core::convert public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CONVERT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_as_mut<T: AsMut<i32>>(_x: T) {}
fn probe_as_ref<T: AsRef<i32>>(_x: T) {}
fn probe_from<T, U: From<T>>(_x: T) {}
fn probe_into<T, U: Into<U>>(_x: T) {}
fn probe_try_from<T, U: TryFrom<T>>(_x: T) {}
fn probe_try_into<T, U: TryInto<U>>(_x: T) {}
fn probe_infallible(_x: Infallible) {}
fn main() -> i32 {
    0
}
