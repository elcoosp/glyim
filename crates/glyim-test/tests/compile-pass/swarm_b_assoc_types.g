// Compile-pass rung (L1) for LANG-TRAIT-ASSOC-TYPES: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-TRAIT-ASSOC-TYPES, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait Container { type Item; fn get(&self) -> Self::Item; }
struct B { v: i32 }
impl Container for B { type Item = i32; fn get(&self) -> i32 { self.v } }
fn main() -> i32 { B { v: 42 }.get() }
