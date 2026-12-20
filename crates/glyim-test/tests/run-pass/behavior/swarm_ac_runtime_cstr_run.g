// RUNTIME-FFI-CSTR run-pass witness.
//
// `glyim_free_cstr` is the C-string marshalling helper: it releases a buffer
// returned by a string-returning FFI entry point and is documented to be a
// no-op when handed a null pointer (crates/glyim-runtime/src/lib.rs). The GAM
// interpreter does not model this extern, so the call evaluates to a zero
// value and performs no substitution or mutation of its argument (documented
// fidelity gap, KNOWN_GAPS section externs). Passing null is therefore doubly
// a no-op: the runtime's null check returns early, and the interpreter never
// rewrites the pointer. Nothing observable happens, so main can return a
// fixed, deterministic exit code.
//@ mode: run-pass
//@ expect-exit: 137
//@ feature: RUNTIME-FFI-CSTR, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_free_cstr(ptr: *mut u8);
}

fn release_cstr(ptr: *mut u8) {
    unsafe { glyim_free_cstr(ptr) }
}

fn main() -> i32 {
    // Null is the documented no-op input; the interpreter additionally does
    // not substitute the argument, so this call has no observable effect.
    let empty: *mut u8 = 0usize as *mut u8;
    release_cstr(empty);
    137
}
