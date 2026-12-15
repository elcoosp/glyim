// Compile-pass rung (L1) for LANG-TRAIT-DEF: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-TRAIT-DEF, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait Greeter { fn greet(&self) -> i32; }
struct P { n: i32 }
impl Greeter for P { fn greet(&self) -> i32 { self.n + 1 } }
fn main() -> i32 {
    let p = P { n: 41 };
    p.greet()
}
