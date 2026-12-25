// RG-21 stdlib item coverage: core::panic public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PANIC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_panic_any() -> ! { panic_any(1) }
fn probe_panic_any_str() -> ! { panic_any_str("probe") }
fn main() -> i32 {
    0
}
