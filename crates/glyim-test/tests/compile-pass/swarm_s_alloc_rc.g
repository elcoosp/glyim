// Compile-pass rung (L1) for STD-ALLOC-RC: with --with-stdlib, `Rc::new`,
// `Clone::clone`, `strong_count`, `Deref` (deref + borrow) and the `Drop`
// glue typecheck for the alloc `Rc<T>`. Clone is spelled UFCS because the
// method-call form `rc.clone()` currently fails with `unresolved type Self`.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-RC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a: Rc<i32> = Rc::new(21);
    let b: Rc<i32> = Clone::clone(&a);
    let shared = Rc::strong_count(&a);
    let v = *b;
    drop(b);
    let owned = Rc::strong_count(&a);
    drop(a);
    if shared == 2 {
        if owned == 1 {
            if v == 21 { 42 } else { 0 }
        } else { 2 }
    } else { 1 }
}
