// dyn Trait unsizing rejects a concrete type that does not implement
// the trait: `Rock` has no `Speak` impl, so assigning it to a
// `Box<dyn Speak>` is a T0001 mismatch, never a vtable. (Annotation on
// the final line: --with-stdlib shifts diagnostic lines; see
// compiler_layout_size_align_negative.g.)
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: LANG-TRAIT-IMPL, LANG-TRAIT-DYN-OBJ, CODEGEN-LLVM-VTABLES, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Speak { fn speak(&self) -> i32; }
struct Bird { n: i32 }
fn main() -> i32 { let d: Box<dyn Speak> = Box::new(Bird { n: 42 }); d.speak() } //~ ERROR mismatched types
//~| ERROR mismatched types