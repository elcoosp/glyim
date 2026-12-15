// Run-pass rung (L3, GAM) for LANG-TRAIT-DEFAULT-METHODS: a default
// trait method body runs for an impl that only supplies the required
// method. base() = 13, scaled() = 13 + 100 = 113.
//@ mode: run-pass
//@ expect-exit: 113
//@ feature: LANG-TRAIT-DEFAULT-METHODS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Scaler {
    fn base(&self) -> i32;
    fn scaled(&self) -> i32 { self.base() + 100 }
}
struct P { n: i32 }
impl Scaler for P { fn base(&self) -> i32 { self.n } }
fn main() -> i32 {
    let p = P { n: 13 };
    p.scaled()
}
