// CT-5 negative fixture for T0051 (trait not implemented): calling a
// method declared by an in-crate trait on a type that has no impl. The
// LSP turns this into an "implement missing trait" code action.
//@ mode: compile-fail
//@ expect-error-code: T0051
//@ feature: LANG-TRAIT-IMPL, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Foo { fn foo(&self) -> i32; }
struct Bar {}
fn main() -> i32 {
    Bar {}.foo() //~ ERROR no method
    //~| ERROR trait `Foo` is not implemented
}
