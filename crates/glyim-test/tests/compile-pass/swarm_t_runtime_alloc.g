// RUNTIME-FFI-ALLOC positive fixture: the allocator entry points
// `glyim_alloc` / `glyim_dealloc` are declared with their raw-pointer
// signatures and threaded through a type-checked allocate/free round trip,
// so the allocator FFI surface type-checks on the GAM backend. Nothing is
// linked or executed: the helper is never called from `main`.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-ALLOC, TOOL-TEST-COMPILE-PASS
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
    42
}
