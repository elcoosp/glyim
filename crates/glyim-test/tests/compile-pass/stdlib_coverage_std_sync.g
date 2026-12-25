// RG-21 stdlib item coverage: std::sync public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-SYNC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_arc(_a: Arc<i32>) {}
fn probe_arc_inner(_a: ArcInner<i32>) {}
fn probe_atomic_u8(_a: AtomicU8) {}
fn probe_barrier(_b: Barrier) {}
fn probe_barrier_wait(_b: BarrierWaitResult) {}
fn probe_condvar(_c: Condvar) {}
fn probe_exclusive(_e: Exclusive<i32>) {}
fn probe_mutex_guard(_g: MutexGuard<i32>) {}
fn probe_mutex_inner(_m: MutexInner) {}
fn probe_once_lock(_o: OnceLock) {}
fn probe_rwlock(_r: RwLock<i32>) {}
fn probe_rwlock_inner(_r: RwLockInner) {}
fn probe_rwlock_read_guard(_g: RwLockReadGuard<i32>) {}
fn probe_rwlock_write_guard(_g: RwLockWriteGuard<i32>) {}
fn main() -> i32 {
    0
}
