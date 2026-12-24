// Compile-pass rung (L1/L2) for STD-STD-THREAD: `thread::current_id`,
// `thread::current` and `ThreadId::from_u64` type-check with the assembled
// stdlib.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-THREAD, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let id = thread::current_id();
    let handle = thread::current();
    let round = ThreadId::from_u64(id.to_u64());
    if handle.id().to_u64() == id.to_u64() && round.to_u64() == id.to_u64() {
        42
    } else {
        1
    }
}
