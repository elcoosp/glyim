// A generic function with a trait bound calls `c.compute(i)` on a bare
// `C` value. The trait method takes `&self`; the receiver must be
// auto-borrowed before devirtualization, or the resolved impl receives the
// struct by value where its signature expects a pointer (segfault on LLVM).
//@ mode: run-pass
//@ expect-exit: 50
//@ feature: LANG-TRAIT-IMPL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Compute {
    fn compute(&self, x: i32) -> i32;
}
struct Adder { k: i32 }
impl Compute for Adder {
    fn compute(&self, x: i32) -> i32 { x + self.k }
}
fn run<C: Compute>(c: C, n: i32) -> i32 {
    let mut i = 0i32;
    let mut sum = 0i32;
    while i < n {
        sum = sum + c.compute(i);
        i = i + 1;
    }
    sum
}
fn main() -> i32 {
    let a = Adder { k: 7 };
    run(a, 100) % 100
}
