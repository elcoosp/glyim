//@ mode: compile-fail
//@ expect-error-code: T0051
//@ feature: LANG-TRAIT-DEFAULT-METHODS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Greet {
    fn name(&self) -> i32;
    fn greet(&self) -> i32 { self.name() + 100 }
}
struct P { n: i32 }
fn main() -> i32 {
    let p = P { n: 5 };
    p.greet() //~ ERROR no method
    //~| ERROR trait `Greet` is not implemented
}
