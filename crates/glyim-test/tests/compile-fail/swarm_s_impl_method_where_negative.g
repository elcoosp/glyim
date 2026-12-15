// The method's where bound is enforced at the use site: NoDouble does
// not implement Doubler.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GENERIC-WHERE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Doubler { fn double(&self) -> i32; }
impl Doubler for i32 { fn double(&self) -> i32 { *self * 2 } }
struct Wrap<T> { v: T }
struct NoDouble { n: i32 }
impl<T> Wrap<T> {
    fn twice(&self) -> i32 where T: Doubler { self.v.double() } //~ ERROR cannot resolve method `double`
}
fn main() -> i32 { let w = Wrap { v: NoDouble { n: 1 } }; w.twice() }
