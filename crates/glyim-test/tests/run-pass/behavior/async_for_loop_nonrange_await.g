// GAP-0006 (non-range half) closure fixture: `.await` inside
// `for v in <iterable>` over a non-range iterable. The desugar
// normalizes the loop to the iterator protocol
// (`let mut __it = <iterable>.into_iter(); while true { let v = match
// __it.next() { Some(v) => v, None => break }; <body> }`) and the
// coroutine machine runs the binding as a *prefix* right before each
// awaited future is created, carrying `v` and `__it` in its S0 state
// across `Poll::Pending`.
//
// Self-contained: the local `Counter` iterator, `Option` and `Poll`
// keep this fixture stdlib-free (the stdlib's `Future` trait has a
// different `poll` signature), so it runs identically on GAM and LLVM.
// `block_on(drain(3))` sums 0+1+2 = 3, pinned as the process exit code.
//@ mode: run-pass
//@ expect-exit: 3
//@ feature: LANG-ASYNC-AWAIT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
enum Poll<T> { Ready(T), Pending }
trait Future {
    type Output;
    fn poll(&mut self) -> Poll<Self::Output>;
}
enum Option<T> { Some(T), None }
struct Counter { n: i32, max: i32 }
impl Counter {
    fn into_iter(self) -> Counter { self }
    fn next(&mut self) -> Option<i32> {
        if self.n < self.max {
            let v = self.n;
            self.n = self.n + 1;
            Option::Some(v)
        } else {
            Option::None
        }
    }
}
async fn dep(x: i32) -> i32 { x }
async fn drain(max: i32) -> i32 {
    let mut acc = 0;
    let c = Counter { n: 0, max: max };
    for v in c {
        acc = acc + dep(v).await;
    }
    acc
}
fn block_on<F: Future>(mut f: F) -> F::Output {
    loop {
        match f.poll() {
            Poll::Ready(v) => return v,
            Poll::Pending => { }
        }
    }
}
fn main() -> i32 { block_on(drain(3)) }
