// A blanket impl gated on `Send` cannot apply to a type parameter that
// carries no `Send` bound: the trait solver cannot prove `U: Send`, so the
// auto-trait obligation is left unfulfilled.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-SOLVE-AUTO-TRAITS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Sink { fn sink(self) -> i32; }
impl<T: Send> Sink for T { fn sink(self) -> i32 { 0 } }
fn relay<U>(x: U) -> i32 { x.sink() } //~ ERROR no method `sink` found for type
//~| ERROR trait `Sink` is not implemented for `U`
fn main() -> i32 { relay(0) }
