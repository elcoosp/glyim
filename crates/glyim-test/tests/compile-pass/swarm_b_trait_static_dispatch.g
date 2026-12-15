// Compile-pass rung (L1) for LANG-TRAIT-STATIC-DISP: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-TRAIT-STATIC-DISP, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait Greeter { fn greet(self) -> i32; }
struct P { n: i32 }
impl Greeter for P { fn greet(self) -> i32 { self.n + 1 } }
fn call<G: Greeter>(g: G) -> i32 { g.greet() }
fn main() -> i32 { call(P { n: 41 }) }
