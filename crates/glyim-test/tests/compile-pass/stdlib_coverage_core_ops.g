// RG-21 stdlib item coverage: core::ops public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-OPS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_add<T: Add<T>>(_x: T) {}
fn probe_add_assign<T: AddAssign<T>>(_x: T) {}
fn probe_sub<T: Sub<T>>(_x: T) {}
fn probe_sub_assign<T: SubAssign<T>>(_x: T) {}
fn probe_mul<T: Mul<T>>(_x: T) {}
fn probe_mul_assign<T: MulAssign<T>>(_x: T) {}
fn probe_div<T: Div<T>>(_x: T) {}
fn probe_div_assign<T: DivAssign<T>>(_x: T) {}
fn probe_rem<T: Rem<T>>(_x: T) {}
fn probe_bit_and<T: BitAnd<T>>(_x: T) {}
fn probe_bit_or<T: BitOr<T>>(_x: T) {}
fn probe_bit_xor<T: BitXor<T>>(_x: T) {}
fn probe_shl<T: Shl<i32>>(_x: T) {}
fn probe_shr<T: Shr<i32>>(_x: T) {}
fn probe_neg<T: Neg>(_x: T) {}
fn probe_not<T: Not>(_x: T) {}
fn probe_deref<T: Deref>(_x: T) {}
fn probe_deref_mut<T: DerefMut>(_x: T) {}
fn probe_fn_mut<T: FnMut<i32>>(_x: T) {}
fn probe_index<T: Index<usize>>(_x: T) {}
fn probe_index_mut<T: IndexMut<usize>>(_x: T) {}
fn probe_range(_x: Range<i32>) {}
fn probe_range_from(_x: RangeFrom<i32>) {}
fn probe_range_full(_x: RangeFull) {}
fn probe_range_inclusive(_x: RangeInclusive<i32>) {}
fn probe_range_to(_x: RangeTo<i32>) {}
fn probe_range_to_inclusive(_x: RangeToInclusive<i32>) {}
fn main() -> i32 {
    0
}
