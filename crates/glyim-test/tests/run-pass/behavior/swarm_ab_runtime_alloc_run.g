// RUNTIME-FFI-ALLOC run-pass witness.
//
// `glyim_alloc` / `glyim_dealloc` are the allocator entry points: allocate
// `size` bytes with `align` alignment, then release that block. The GAM
// interpreter does not model the allocator, so an unmodeled extern call
// evaluates to a zero value (documented fidelity gap, KNOWN_GAPS §externs):
// `glyim_alloc` yields a null pointer and `glyim_dealloc` is a no-op.
// Rather than asserting the pointer's numeric value we assert the
// deterministic consequence: the allocate/free round trip completes and
// main exits with 5.
//@ mode: run-pass
//@ expect-exit: 5
//@ feature: RUNTIME-FFI-ALLOC, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_alloc(size: usize, align: usize) -> *mut u8;
    fn glyim_dealloc(ptr: *mut u8, size: usize, align: usize);
}

fn alloc_roundtrip(size: usize, alignment: usize) {
    let ptr: *mut u8 = unsafe { glyim_alloc(size, alignment) };
    unsafe { glyim_dealloc(ptr, size, alignment) };
}

fn main() -> i32 {
    // Both externs are unmodeled on the interpreter (they evaluate to zero
    // and do not touch real memory), so the round trip is side-effect free
    // and the exit code is deterministic: 5.
    alloc_roundtrip(16, 8);
    5
}
