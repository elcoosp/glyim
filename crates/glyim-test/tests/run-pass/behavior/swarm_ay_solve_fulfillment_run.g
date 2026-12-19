// Fulfillment obligations queued by a generic call, a where-clause pair and
// an inherent-method call all discharge during checking, and the program
// runs to completion on both backends: 10 + (6 + 20) + 6 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-SOLVE-FULFILLMENT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Scale { fn scale(self, by: i32) -> i32; }
impl Scale for i32 { fn scale(self, by: i32) -> i32 { self * by } }
fn twice<T: Scale>(x: T) -> i32 { x.scale(2) }
fn pick<A, B>(a: A, b: B) -> i32 where A: Scale, B: Scale { a.scale(3) + b.scale(4) }
fn main() -> i32 { twice(5) + pick(2, 5) + 6 }
