// Static dispatch: a generic function bounded by a trait resolves the
// trait method call through the concrete instantiation (by-value
// `self` receiver), returning 41 + 1.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-TRAIT-STATIC-DISP, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Greeter { fn greet(self) -> i32; }
struct P { n: i32 }
impl Greeter for P { fn greet(self) -> i32 { self.n + 1 } }
fn call<G: Greeter>(g: G) -> i32 { g.greet() }
fn main() -> i32 { call(P { n: 41 }) }
