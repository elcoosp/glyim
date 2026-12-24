// `*rc` on an overloaded `Deref` must call `Deref::deref` and read the
// pointee, not the ADT's raw pointer field.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-ALLOC-RC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let rc: Rc<i32> = Rc::new(19);
    *rc + 23
}
