// CT-5 negative fixture for T0060 (await-in-loop shape): `.await` inside a
// `for` loop whose pattern is DESTRUCTURING over a RANGE. The range
// normalization renames the loop variable to a synthetic iterator local and
// cannot rename every pattern binding, so the async-v2 lowering rejects the
// program with the loud T0060 hard error rather than silently miscompiling.
// (Non-range iterables and plain-binding patterns are supported since
// GAP-0006 closed; this is the remaining unsupported shape.)
//@ mode: compile-fail
//@ expect-error-code: T0060
//@ feature: LANG-ASYNC-AWAIT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
enum Poll<T> { Ready(T), Pending }
trait Future {
    type Output;
    fn poll(&mut self) -> Poll<Self::Output>;
}
async fn tick(v: i32) -> i32 { v + 1 }
async fn drain(n: i32) -> i32 {
    let mut acc = 0;
    for (a, b) in 0..n {
        acc = acc + tick(a).await + b; //~ ERROR inside a loop body is not yet supported
    }
    acc
}
fn main() -> i32 { 0 }
