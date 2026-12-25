// RG-21 stdlib item coverage: core::ptr public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PTR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_non_null(_p: NonNull<i32>) {}
fn probe_ptr() {
    let mut value = 0i32;
    let src = &value as *const i32;
    let dst = &mut value as *mut i32;
    ptr::copy(src, dst, 1);
    ptr::copy_nonoverlapping(src, dst, 1);
    let _null = ptr::null::<i32>();
    let _null_mut = ptr::null_mut::<i32>();
    if false {
        ptr::drop_in_place(dst);
    }
    let _wrapped = NonNull::new(dst);
}
fn main() -> i32 {
    0
}
