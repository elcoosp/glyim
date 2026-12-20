// RUNTIME-FFI-ERRNO negative fixture: the `glyim_errno` runtime hook is
// declared with its C signature (no parameters, i32 result) and then called
// against that signature. Passing an argument to a nullary extern fn and
// binding its i32 result to a non-i32 type are both hard type errors, so the
// errno FFI surface is checked on the GAM backend without linking or codegen.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-ERRNO, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_errno() -> i32;
}

fn last_errno() -> i32 {
    unsafe { glyim_errno() }
}

fn main() -> i32 {
    // glyim_errno takes no arguments at all.
    let a: i32 = unsafe { glyim_errno(1i32) }; //~ ERROR this function takes 0 argument(s) but 1 were supplied
    // glyim_errno returns i32, not bool.
    let b: bool = unsafe { glyim_errno() }; //~ ERROR mismatched types
    let _ = (a, b);
    last_errno()
}
