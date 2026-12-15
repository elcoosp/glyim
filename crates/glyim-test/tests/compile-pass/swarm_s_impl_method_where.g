// Compile-pass rung (L1) for impl-method where clauses.
//@ mode: compile-pass
//@ feature: LANG-GENERIC-WHERE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait Doubler { fn double(&self) -> i32; }
impl Doubler for i32 { fn double(&self) -> i32 { *self * 2 } }
struct Wrap<T> { v: T }
impl<T> Wrap<T> {
    fn twice(&self) -> i32 where T: Doubler { self.v.double() }
}
fn main() -> i32 { Wrap { v: 21 }.twice() }
