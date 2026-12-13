// Strict-xfail witness for GAP-0015 (found 2026-12-13 while closing
// GAP-0014): inside a generic trait-bound body, consuming the same
// owned value twice through a trait method compiles silently.
// Trait-bound calls lower as `DynamicCall` (the concrete impl is only
// known after monomorphization), and their arguments keep the historic
// operand `Copy` — there is no signature to consult at lowering time,
// so move analysis never records the transfer. Direct (non-generic)
// calls are diagnosed (GAP-0014); generic-bound `DynamicCall` args are
// the remaining hole.
//
// While GAP-0015 is open this fixture pins the silent outcome (exit 0);
// when `DynamicCall` arguments are recorded as moves it becomes a
// compile error and this fixture FAILS with `known-gap GAP-0015
// closed` (strict xfail) — retire it and migrate to a compile-fail
// fixture then.
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam
//@ known-gap: GAP-0015
trait Consume { fn take(self) -> i32; }
struct Bag { items: Vec<i32> }
impl Consume for Bag { fn take(self) -> i32 { self.items.len() as i32 } }
fn twice<T: Consume>(x: T) -> i32 {
    let _a = x.take();
    x.take()
}
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    twice(a)
}
