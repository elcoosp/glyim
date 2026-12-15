// LANG-GENERIC-WHERE negative: bounds are enforced, not merely
// accepted. `Bar` has no `Foo` impl, so instantiating
// `f<T>(x: T) -> i32 where T: Foo { x.foo() }` at `T = Bar` cannot
// resolve `foo` and must fail with T0001 (the same diagnostic the
// inline-bound spelling `f<T: Foo>` produces).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-GENERIC-WHERE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Foo { fn foo(&self) -> i32; }
struct Bar { n: i32 }
fn f<T>(x: T) -> i32 where T: Foo { x.foo() } //~ ERROR trait bound
fn main() -> i32 { f(Bar { n: 42 }) }
