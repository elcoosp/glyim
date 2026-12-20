// RUNTIME-FFI-ERRNO positive fixture: the `glyim_errno` runtime hook is
// declared with its C signature and called through a wrapper, so the errno
// FFI surface type-checks on the GAM backend without linking or codegen.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-ERRNO, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    fn glyim_errno() -> i32;
}
fn last_errno() -> i32 {
    unsafe { glyim_errno() }
}
fn main() -> i32 {
    let code = last_errno();
    if code == 0 { 42 } else { 43 }
}
