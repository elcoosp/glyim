// RG-21 stdlib item coverage: core::iter public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-ITER, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_double_ended<I: DoubleEndedIterator>(_it: I) {}
fn probe_exact_size<I: ExactSizeIterator>(_it: I) {}
fn probe_from_iterator<T: FromIterator<i32>>(_x: T) {}
fn probe_into_iterator<T: IntoIterator>(_x: T) {}
fn probe_enumerate(_it: Enumerate<RangeIterI32>) {}
fn probe_filter(_it: Filter<RangeIterI32>) {}
fn probe_map(_it: Map<RangeIterI32, i32>) {}
fn probe_skip(_it: Skip<RangeIterI32>) {}
fn probe_take(_it: Take<RangeIterI32>) {}
fn probe_once(_it: Once<i32>) {}
fn probe_repeat(_it: Repeat<i32>) {}
fn probe_iter(_it: Iter<i32>) {}
fn probe_range_iter_i32(_it: RangeIterI32) {}
fn probe_range_iter(_it: RangeIter) {}
fn probe_once_fn() { let _it = iter::once(1); }
fn probe_repeat_fn() { let _it = iter::repeat(1); }
fn main() -> i32 {
    0
}
