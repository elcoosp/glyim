// Method syntax on a generic impl whose signature mentions `Self`
// (`impl<T> Clone for Rc<T> { fn clone(&self) -> Self }`): the impl-candidate
// scan must bind `Self` to the impl self type before resolving the method
// signature, exactly like the other resolution paths. Before the fix this
// was `T0001: unresolved type Self`.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ timeout: 180
//@ feature: STD-ALLOC-RC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let rc: Rc<i32> = Rc::new(41);
    let rc2 = rc.clone();
    *rc2
}
