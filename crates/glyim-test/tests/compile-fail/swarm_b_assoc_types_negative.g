// Compile-fail rung (L2) for LANG-TRAIT-ASSOC-TYPES.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TRAIT-ASSOC-TYPES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Container { type Item; fn get(&self) -> Self::Item; }
struct B { v: i32 }
impl Container for B { type Item = i32; fn get(&self) -> i32 { self.v } }
fn main() -> i32 {
    let ok: bool = B { v: 42 }.get(); //~ ERROR mismatched types
    0
}
