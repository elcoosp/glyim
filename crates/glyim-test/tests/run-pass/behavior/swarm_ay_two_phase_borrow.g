// Two-phase borrow: the mutable receiver borrow for `set` is reserved while
// `s.n` is read to compute the argument, then activated for the call. The
// program runs on both backends and returns the assigned value.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-BCK-TWO-PHASE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct S { n: i32 }
impl S {
    fn set(&mut self, x: i32) { self.n = x; }
}
fn main() -> i32 {
    let mut s = S { n: 0 };
    s.set(s.n + 42);
    s.n
}
