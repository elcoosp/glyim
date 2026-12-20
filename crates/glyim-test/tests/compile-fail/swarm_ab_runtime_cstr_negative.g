// RUNTIME-FFI-CSTR negative fixture: the C-string marshalling helper
// `glyim_free_cstr` is declared with the same raw-pointer signature as the
// compile-pass companion swarm_s_runtime_cstr.g (`ptr: *mut u8`), then called
// against that surface in the two ways typeck must reject: a bool where a
// `*mut u8` is expected, and an extra argument beyond its single parameter.
// The FFI boundary is never silently coerced.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-CSTR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_free_cstr(ptr: *mut u8);
}
fn main() -> i32 {
    // Wrong argument type: glyim_free_cstr's parameter is *mut u8, not bool.
    unsafe { glyim_free_cstr(true) }; //~ ERROR mismatched types: *mut u8 vs bool
    // Wrong argument count: glyim_free_cstr declares exactly one parameter.
    let ptr: *mut u8 = 0usize as *mut u8;
    unsafe { glyim_free_cstr(ptr, 0usize) }; //~ ERROR this function takes 1 argument(s) but 2 were supplied
    0
}
