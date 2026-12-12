// Strict-xfail witness for GAP-0006 (plan §3.3): the async-v2 loop-await
// state machine supports `while` bodies, `for i in a..b` bodies (the
// GAP-0001 closure), unbounded `loop` bodies and — since the non-range
// iterator-protocol closure — `for v in <iterable>` bodies with a simple
// binding. A DESTRUCTURING loop pattern (`for (a, b) in ..`) still cannot
// be re-driven: the machine carries the iterator state under a synthetic
// name and would have to rename every pattern binding. While GAP-0006 is
// open for this shape, the compiler must keep rejecting the program with
// the loud T0060 hard error rather than silently miscompiling it.
//
// The `//@ known-gap:` header joins this fixture to
// `ledger/gaps/known/0003-await-loop-shapes.toml`; `ledger check` verifies
// the header names the gap and that the gap entry points back here. When
// destructuring loop patterns land, this fixture FAILS with
// `known-gap GAP-0006 closed` (strict xfail): retire the witness in the
// same change — migrate the program to the pass corpus and flip the
// ledger gap entry.
//@ mode: compile-fail
//@ expect-error-code: T0060
//@ feature: LANG-ASYNC-AWAIT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
//@ known-gap: GAP-0006
enum Poll<T> { Ready(T), Pending }
trait Future {
    type Output;
    fn poll(&mut self) -> Poll<Self::Output>;
}
async fn tick(v: i32) -> i32 { v + 1 }
async fn drain(vals: Vec<(i32, i32)>) -> i32 {
    let mut acc = 0;
    for (a, b) in vals {
        acc = acc + tick(a).await + b; //~ ERROR inside a loop body is not yet supported
    }
    acc
}
fn main() -> i32 { 0 }
