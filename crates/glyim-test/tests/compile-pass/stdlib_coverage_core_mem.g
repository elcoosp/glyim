// RG-21 stdlib item coverage: core::mem public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-MEM, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_manually_drop(_x: ManuallyDrop<i32>) {}
fn probe_mem<T>(mut a: T, mut b: T) -> usize {
    let size = size_of_val(&a);
    let align = align_of_val(&a);
    let drop = mem::needs_drop::<T>();
    swap(&mut a, &mut b);
    let old = replace(&mut a, b);
    forget(old);
    if drop { size + align } else { size }
}
fn main() -> i32 {
    0
}
