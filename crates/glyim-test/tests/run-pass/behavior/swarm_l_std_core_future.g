// Run-pass rung (L3) for STD-CORE-FUTURE: a `Poll::Ready(42)` value
// matches its Ready arm and yields the payload 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-FUTURE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 { let p: Poll<i32> = Poll::Ready(42); match p { Poll::Ready(v) => v, Poll::Pending => 1 } }
