//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-PANIC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" { fn glyim_panic(msg: *const u8, len: usize) -> !; }
fn main() -> i32 {
    unsafe { glyim_panic(42, 2) } //~ ERROR mismatched types
}
