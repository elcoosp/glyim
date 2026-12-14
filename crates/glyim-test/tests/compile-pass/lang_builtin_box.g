// `Box<T>` is a compiler-known builtin type: constructing one needs no
// stdlib import and must type-check end to end.
//@ mode: compile-pass
//@ feature: LANG-BUILTIN-BOX, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let b = Box::new(5);
    let c = Box::new(7);
    0
}
