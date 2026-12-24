// `thread` identity surface: current thread handle/id and ThreadId round-trip.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-THREAD, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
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
