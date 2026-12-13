// GAP-0015 regression fixture (was the strict-xfail witness
// `run-pass/behavior/generic_trait_double_consume_known_gap.g`):
// inside a generic trait-bound body, consuming the same owned value
// twice through a by-value trait method is a hard borrow error.
// Trait-bound calls lower as `DynamicCall`; the trait declaration's
// recorded self kind distinguishes a by-value receiver (a move) from
// a borrowed one, so the second `x.take()` is diagnosed instead of
// silently reading moved-from storage.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
trait Consume { fn take(self) -> i32; }
struct Bag { items: Vec<i32> }
impl Consume for Bag { fn take(self) -> i32 { self.items.len() as i32 } }
fn twice<T: Consume>(x: T) -> i32 {
    let _a = x.take();
    x.take() //~ ERROR use of moved value
}
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    twice(a)
}
