// Compile-fail rung (L2) for LANG-TRAIT-DEF.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TRAIT-DEF, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Greeter { fn greet(&self) -> i32; }
struct P { n: i32 }
impl Greeter for P { fn greet(&self) -> i32 { self.n + 1 } }
fn main() -> i32 {
    let p = P { n: 41 };
    let ok: bool = p.greet(); //~ ERROR mismatched types
    0
}
