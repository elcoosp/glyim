// `task::block_on` drives a future that is immediately Ready. The future's
// poll returns a constant so the interpreter does not need `self` field
// projection through the generic receiver path.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-TASK, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Ready;

impl Future for Ready {
    type Output = i32;
    fn poll(&mut self, _cx: &mut Context) -> Poll<i32> {
        Poll::Ready(42)
    }
}

fn main() -> i32 {
    task::block_on(Ready)
}
