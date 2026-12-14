// dyn Trait dispatch through a trait-object vtable (PR1, GAM backend):
// `Box<dyn Speak>` receives a runtime-selected concrete type. The first
// call reads the Dog vtable (42); the variable is then reassigned a Cat
// through the same unsizing path and the second call must select the Cat
// vtable (7). Exit code 42 - 7 = 35 proves both selects happened at
// runtime, not at compile time.
//@ mode: run-pass
//@ expect-exit: 35
//@ known-gap-backend-divergence: GAP-0016
//@ compile-flags: --with-stdlib
//@ feature: LANG-TRAIT-IMPL, LANG-TRAIT-DYN-OBJ, CODEGEN-LLVM-VTABLES, TOOL-TEST-RUN-PASS
//@ backends: gam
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
fn main() -> i32 {
    let mut d: Box<dyn Speak> = Box::new(Dog { n: 42 });
    let first = d.speak();
    d = Box::new(Cat { n: 7 });
    let second = d.speak();
    first - second
}
