// Compile-fail rung (L2) for STD-STD-TASK: `task::block_on` returns the
// future's `Output`, so binding the `i32` result to a `bool` is a hard type
// error. Final-line annotation because `--with-stdlib` shifts line numbers.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-STD-TASK, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Ready; impl Future for Ready { type Output = i32; fn poll(&mut self, _cx: &mut Context) -> Poll<i32> { Poll::Ready(42) } } fn main() -> i32 { let v: bool = task::block_on(Ready); v as i32 } //~ ERROR mismatched types