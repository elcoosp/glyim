// Compile-pass rung (L1) for STD-ALLOC-GLOBALALLOC: `Layout::from_size_align`
// type-checks and the `GLOBAL` allocator's `GlobalAlloc` impl resolves for
// both `alloc` and `dealloc` through the trait.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-GLOBALALLOC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let l = Layout::from_size_align(16, 8).unwrap();
    let p = GLOBAL.alloc(l);
    if p.is_null() { return 1; }
    unsafe { GLOBAL.dealloc(p, l); }
    42
}
