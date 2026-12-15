// Associated types: the trait declares `type Item`, the impl fixes
// it to `i32`, and the method implemented against that declaration
// returns the stored value.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-TRAIT-ASSOC-TYPES, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Container { type Item; fn get(&self) -> Self::Item; }
struct B { v: i32 }
impl Container for B { type Item = i32; fn get(&self) -> i32 { self.v } }
fn main() -> i32 { B { v: 42 }.get() }
