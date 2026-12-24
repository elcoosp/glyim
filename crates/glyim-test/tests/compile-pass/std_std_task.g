// Compile-pass rung (L1/L2) for STD-STD-TASK: `task::block_on` drives a
// `Future` whose `poll` returns an immediate `Ready`.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-TASK, TOOL-TEST-COMPILE-PASS
//@ backends: gam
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
