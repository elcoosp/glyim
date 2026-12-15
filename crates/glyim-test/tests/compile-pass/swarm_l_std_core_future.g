// Compile-pass rung (L1) for STD-CORE-FUTURE: with --with-stdlib,
// `Poll::Ready`/`Poll::Pending` resolve and match with payload
// binding.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-FUTURE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 { let p: Poll<i32> = Poll::Ready(42); match p { Poll::Ready(v) => v, Poll::Pending => 1 } }
