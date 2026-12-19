// The thread module is part of the assembled stdlib: current_id()
// yields a ThreadId whose numeric value is non-negative, and
// yield_now() is callable. Native is not claimed (from_utf8 intrinsic
// lowering is still missing in LLVM codegen).
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-THREAD, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let id = thread::current_id();
    thread::yield_now();
    if id.to_u64() >= 0 { 42 } else { 1 }
}
