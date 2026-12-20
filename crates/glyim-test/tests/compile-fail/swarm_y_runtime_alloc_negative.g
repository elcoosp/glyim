// RUNTIME-FFI-ALLOC negative fixture: the allocator entry points
// `glyim_alloc` / `glyim_dealloc` are declared with the same raw-pointer
// signatures as the compile-pass companion swarm_t_runtime_alloc.g, then
// called against that surface in the two ways typeck must reject: a bool
// where `glyim_alloc` expects a `usize` size, and one argument short of
// `glyim_dealloc`'s three parameters. Never silently coerced, never a
// miscompiled allocation.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-ALLOC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_alloc(size: usize, align: usize) -> *mut u8;
    fn glyim_dealloc(ptr: *mut u8, size: usize, align: usize);
}
fn main() -> i32 {
    // Wrong argument type: glyim_alloc's first parameter is usize, not bool.
    let ptr: *mut u8 = unsafe { glyim_alloc(true, 8usize) }; //~ ERROR mismatched types
    // Wrong argument count: glyim_dealloc declares three parameters.
    unsafe { glyim_dealloc(ptr, 8usize) }; //~ ERROR this function takes 3 argument(s) but 2 were supplied
    0
}
