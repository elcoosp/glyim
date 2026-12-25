// RG-21 stdlib item coverage: alloc::alloc, alloc::rc and alloc::vec public
// items referenced under the assembled stdlib.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-GLOBALALLOC, STD-ALLOC-RC, STD-ALLOC-VEC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_layout_error(err: LayoutError) -> LayoutError { err }
fn probe_global_alloc<A: GlobalAlloc>(_alloc: A) {}
fn probe_handle_alloc_error(layout: Layout) -> i32 {
    if layout.size() == 0 { 0 } else { handle_alloc_error(layout) }
}
fn probe_rc_inner(_inner: RcInner<i32>) {}
fn probe_vec_into_iter(_iter: VecIntoIter<i32>) {}
fn main() -> i32 {
    0
}
