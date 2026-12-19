// Compile-pass rung (L1) for COMPILER-SOLVE-FULFILLMENT: a user trait with a
// concrete impl, a generic bound, and a where-clause pair each queue an
// obligation that the fulfillment context discharges during checking.
//@ mode: compile-pass
//@ feature: COMPILER-SOLVE-FULFILLMENT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait Area { fn area(self) -> i32; }
impl Area for i32 { fn area(self) -> i32 { self * self } }
fn require<T: Area>(x: T) -> i32 { x.area() }
fn pair<A, B>(a: A, b: B) -> i32 where A: Area, B: Area { a.area() + b.area() }
fn main() -> i32 { require(3) + pair(4, 5) - 9 }
