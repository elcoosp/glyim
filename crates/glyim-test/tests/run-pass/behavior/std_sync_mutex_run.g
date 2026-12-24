// `sync` Mutex surface: construct, lock, read through the guard, release,
// then re-acquire with try_lock.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-SYNC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let m = Mutex::new(41);
    {
        let guard = m.lock();
        if *guard != 41 {
            return 1;
        }
    }
    if m.try_lock().is_some() {
        42
    } else {
        0
    }
}
