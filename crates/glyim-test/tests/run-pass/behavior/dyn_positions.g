// dyn Trait fattening outside let/assign: return, struct field and argument
// positions. Each site must build the same `{data, vtable}` pair, so a value
// fattened in one position dispatches correctly after being moved through
// another.
//
// `make()` returns `Box<dyn Speak>` holding Dog(42); `Holder.d` starts as
// Dog(42) and is reassigned Cat(7); `call_it` takes Dog(10) by value.
// Exit code 42 - 7 + 10 = 45 proves the return, field-reassignment and
// argument vtables were all selected at runtime.
//@ mode: run-pass
//@ expect-exit: 45
//@ compile-flags: --with-stdlib
//@ feature: LANG-TRAIT-IMPL, LANG-TRAIT-DYN-OBJ, CODEGEN-LLVM-VTABLES, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Speak {
    fn speak(&self) -> i32;
}
struct Dog {
    n: i32,
}
struct Cat {
    n: i32,
}
impl Speak for Dog {
    fn speak(&self) -> i32 {
        self.n
    }
}
impl Speak for Cat {
    fn speak(&self) -> i32 {
        self.n
    }
}
struct Holder {
    d: Box<dyn Speak>,
}
fn make() -> Box<dyn Speak> {
    Box::new(Dog { n: 42 })
}
fn call_it(d: Box<dyn Speak>) -> i32 {
    d.speak()
}
fn main() -> i32 {
    let ret = make().speak();
    let mut h = Holder { d: Box::new(Dog { n: 42 }) };
    let init = h.d.speak();
    h.d = Box::new(Cat { n: 7 });
    let reassigned = h.d.speak();
    let arg = call_it(Box::new(Dog { n: 10 }));
    // 42 - 42 + 42 - 7 + 10 = 45
    (ret - init) + (init - reassigned) + arg
}
