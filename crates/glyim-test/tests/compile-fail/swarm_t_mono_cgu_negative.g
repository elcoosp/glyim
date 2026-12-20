// COMPILER-MONO-CGU: post-monomorphization witness. `needs_foo` type-checks
// for the parametric `T: Foo`, but its only instantiation, `T = Bar`, has no
// `impl Foo for Bar`. The virtual `foo` call cannot be devirtualized while the
// mono set is partitioned into codegen units, so it is rejected at mono time
// (never reaching codegen).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-MONO-CGU, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Foo { fn foo(&self) -> i32; }
struct Bar;
fn needs_foo<T: Foo>(x: T) -> i32 { x.foo() } //~ ERROR is not satisfied
fn main() -> i32 { needs_foo(Bar) }
