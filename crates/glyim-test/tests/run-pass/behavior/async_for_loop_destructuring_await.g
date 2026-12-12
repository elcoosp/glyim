// GAP-0006 closure fixture (was the strict-xfail witness
// `compile-fail/async-await-in-non-range-for-known-gap.g`): `.await`
// inside a `for` loop with a DESTRUCTURING pattern. The desugar
// normalizes the loop to the iterator protocol and applies the original
// pattern to the fetched item:
//
//   let mut __it = <iterable>.into_iter();
//   while true {
//       let (a, b) = match __it.next() { Option::Some(__item) => __item,
//                                        Option::None => break };
//       <body>
//   }
//
// Every name the pattern binds (`a`, `b`) is a carried prefix binding:
// the machine runs the binding right before creating each awaited
// future and keeps `a`, `b`, `__it` in its S0 state across
// `Poll::Pending`.
//
// Self-contained (local iterator/Option/Poll, no stdlib), so it runs
// identically on GAM and LLVM. `block_on(drain(3))` sums
// (0+1+2) + (0+10+20) = 33, pinned as the process exit code.
//@ mode: run-pass
//@ expect-exit: 33
//@ feature: LANG-ASYNC-AWAIT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
enum Poll<T> { Ready(T), Pending }
trait Future {
    type Output;
    fn poll(&mut self) -> Poll<Self::Output>;
}
enum Option<T> { Some(T), None }
struct Pairs { n: i32, max: i32 }
impl Pairs {
    fn into_iter(self) -> Pairs { self }
    fn next(&mut self) -> Option<(i32, i32)> {
        if self.n < self.max {
            let v = (self.n, self.n * 10);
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
    let src = Pairs { n: 0, max: max };
    for (a, b) in src {
        acc = acc + dep(a).await + b;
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
