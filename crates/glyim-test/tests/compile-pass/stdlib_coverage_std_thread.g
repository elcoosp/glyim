// RG-21 stdlib item coverage: std::thread public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-THREAD, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_builder(_b: Builder) {}
fn probe_join_handle(_h: JoinHandle<i32>) {}
fn probe_result_slot(_s: ResultSlot<i32>) {}
fn probe_spawn_payload<F, T>(_p: SpawnPayload<F, T>) {}
fn probe_thread(_t: Thread) {}
fn probe_constants() { let _a = thread::DEFAULT_STACK_SIZE; let _b = thread::MAX_THREADS; }
fn probe_thread_calls() {
    let _n = thread::available_parallelism();
    thread::hint_spin_loop();
    thread::yield_now();
    thread::park();
    thread::park_timeout(time::Duration::from_millis(1));
    thread::sleep(time::Duration::from_millis(1));
    let current = thread::current();
    thread::unpark(&current);
    let _h = thread::spawn_impl(|| 1, Option::None, Option::None);
    let _s = thread::spawn(|| 1);
    let _g = thread::thread_trampoline::<i32, i32>;
}
fn main() -> i32 {
    0
}
