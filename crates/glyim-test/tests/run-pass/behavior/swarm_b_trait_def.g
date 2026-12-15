// A `trait` declaration with a required method: the implementor
// supplies the body and a direct method call dispatches to it.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-TRAIT-DEF, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Greeter { fn greet(&self) -> i32; }
struct P { n: i32 }
impl Greeter for P { fn greet(&self) -> i32 { self.n + 1 } }
fn main() -> i32 {
    let p = P { n: 41 };
    p.greet()
}
