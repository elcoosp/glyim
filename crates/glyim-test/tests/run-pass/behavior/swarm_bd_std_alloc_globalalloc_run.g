// Run-pass rung (L3/L4) for STD-ALLOC-GLOBALALLOC: `Layout` construction and
// the `GLOBAL` allocator's `alloc`/`dealloc` round-trip through the
// `GlobalAlloc` trait. The allocation is freed before returning.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-ALLOC-GLOBALALLOC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let l = Layout::from_size_align(16, 8).unwrap();
    let p = GLOBAL.alloc(l);
    if p.is_null() { return 1; }
    unsafe { GLOBAL.dealloc(p, l); }
    42
}
