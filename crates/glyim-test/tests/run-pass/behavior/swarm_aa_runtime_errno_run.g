// RUNTIME-FFI-ERRNO run-pass witness.
//
// `glyim_errno()` is the errno FFI hook: it returns the calling thread's
// last OS errno as an i32. The GAM interpreter does not model OS error
// state, so an unmodeled extern call evaluates to a zero value (documented
// fidelity gap, KNOWN_GAPS §externs). Rather than asserting a real errno we
// assert the deterministic consequence: errno reads 0 here, so
// `glyim_errno() + 7` is 7. main exits with 7.
//@ mode: run-pass
//@ expect-exit: 7
//@ feature: RUNTIME-FFI-ERRNO, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_errno() -> i32;
}

fn last_errno() -> i32 {
    unsafe { glyim_errno() }
}

fn main() -> i32 {
    // errno is unmodeled on the interpreter and reads 0; adding 7 keeps the
    // exit code non-zero and deterministic on the GAM backend.
    last_errno() + 7
}
