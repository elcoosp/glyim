// A call that instantiates a bounded generic with a type that has no impl
// leaves the `Show` obligation unfulfilled, so method resolution fails.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-SOLVE-FULFILLMENT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Show { fn show(self) -> i32; }
struct Hidden { n: i32 }
fn need<T: Show>(x: T) -> i32 { x.show() } //~ ERROR the trait bound
fn main() -> i32 {
    need(Hidden { n: 1 })
}
