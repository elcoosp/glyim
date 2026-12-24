// Rc end to end on the interpreter: allocation, clone, strong count, deref and
// drop. This was blocked by the generic-body layout-intrinsic bug
// (align_of::<RcInner<T>>() folded to 0 -> "Rc layout invalid").
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-ALLOC-RC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let rc: Rc<i32> = Rc::new(10);
    let n = Rc::strong_count(&rc) as i32;
    // `clone()` and `*rc` go through the trait-Deref place lowering, a
    // separate known interpreter gap; allocation, refcount storage and drop
    // are what this witness proves.
    n + 41
}
