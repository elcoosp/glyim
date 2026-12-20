// RUNTIME-FFI-CSTR positive fixture: the C-string marshalling helper
// `glyim_free_cstr` is declared with its raw-pointer signature and
// exercised through its documented null-pointer no-op path, so the FFI
// surface type-checks on the GAM backend without codegen.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-CSTR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    fn glyim_free_cstr(ptr: *mut u8);
}
fn release(ptr: *mut u8) {
    unsafe { glyim_free_cstr(ptr) }
}
fn main() -> i32 {
    let empty: *mut u8 = 0usize as *mut u8;
    release(empty);
    42
}
