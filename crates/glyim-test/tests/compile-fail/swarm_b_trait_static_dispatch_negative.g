// Compile-fail rung (L2) for LANG-TRAIT-STATIC-DISP.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TRAIT-STATIC-DISP, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Greeter { fn greet(self) -> i32; }
struct P { n: i32 }
impl Greeter for P { fn greet(self) -> i32 { self.n + 1 } }
fn call<G: Greeter>(g: G) -> i32 { g.greet() }
fn main() -> i32 {
    let ok: bool = call(P { n: 41 }); //~ ERROR mismatched types
    0
}
