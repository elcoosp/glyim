// A second mutable borrow inside the argument of a two-phase call is not
// covered by the reservation: `bump` needs `&mut s` while `set` still holds
// its reserved mutable borrow, so borrowck rejects the call.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: COMPILER-BCK-TWO-PHASE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct S { n: i32 }
impl S {
    fn set(&mut self, x: i32) { self.n = x; }
    fn bump(&mut self) -> i32 { self.n = self.n + 1; self.n }
}
fn main() -> i32 {
    let mut s = S { n: 0 };
    s.set(s.bump()); //~ ERROR cannot borrow
    s.n
}
