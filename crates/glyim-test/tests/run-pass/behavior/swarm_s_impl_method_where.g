// An impl method with its own where clause (`where T: Doubler`) can use
// the bound inside its body: 21.double() through the generic receiver.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-GENERIC-WHERE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Doubler { fn double(&self) -> i32; }
impl Doubler for i32 { fn double(&self) -> i32 { *self * 2 } }
struct Wrap<T> { v: T }
impl<T> Wrap<T> {
    fn twice(&self) -> i32 where T: Doubler { self.v.double() }
}
fn main() -> i32 { Wrap { v: 21 }.twice() }
