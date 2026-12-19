// Associated type projected through a trait impl: `Container::Item` resolves
// to `i32` and the method's return type checks against it.
//@ mode: run-pass
//@ expect-exit: 7
//@ feature: LANG-TRAIT-ASSOC-TYPES, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Container { type Item; fn get(self) -> Self::Item; }
struct Wrapper { v: i32 }
impl Container for Wrapper { type Item = i32; fn get(self) -> i32 { self.v } }
fn main() -> i32 { Wrapper { v: 7 }.get() }
