// CODEGEN-LLVM-VTABLES positive fixture (L1 evidence): dyn trait
// object signatures (unsizing coercion + dyn method dispatch)
// type-check and lower through the trait-object pipeline.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: CODEGEN-LLVM-VTABLES, LANG-TRAIT-DYN-OBJ, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait Speak { fn speak(&self) -> i32; }
struct Dog { n: i32 }
impl Speak for Dog { fn speak(&self) -> i32 { self.n } }
fn call_speak(d: Box<dyn Speak>) -> i32 { d.speak() }
fn main() {}
