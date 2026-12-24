//! Synchronization primitives for the Glyim standard library.
//!
//! This module contains primitives for synchronizing access to shared data
//! across multiple threads.
//!
//! T013-PATCHED [STD-1]: `Mutex<T>` and `RwLock<T>` now hold a `value:
//! UnsafeCell<T>` field so the protected data is actually stored (previously
//! it was dropped on the floor and guards reinterpreted lock state as `T`).
//! The dead `glyim_mutex_lock` extern was removed (no such symbol in the
//! runtime).
//!
//! T014-PATCHED-G [STD-2]: `AtomicBool`/`AtomicUsize`/`AtomicU8` delegate
//! every operation to genuine `std::sync::atomic` FFI in the runtime. The
//! previous `compare_exchange`/`fetch_add`/`fetch_sub` were load-then-store
//! sequences, so two threads could both win a CAS and `Mutex::lock`'s spin
//! loop could admit both into the critical section.
//!
//! T015-PATCHED-G [STD-3]: `Condvar` wraps a runtime-allocated
//! `std::sync::Condvar`; `notify_one`/`notify_all` now actually wake
//! blocked threads. Previously they only decremented a counter while
//! `wait` parked the thread — every waiter blocked forever.

/// A mutual exclusion primitive useful for protecting shared data.
///
/// T013-PATCHED [STD-1]: `value` holds the protected `T`. The previous
/// definition stored *only* the lock state (`inner`) and a `PhantomData<T>`,
/// so `new(t)` dropped the value on the floor and every read through a
/// `MutexGuard` reinterpreted the `MutexInner` bits (an `AtomicBool` plus
/// 63 padding bytes) as `T` — every reader saw lock garbage instead of the
/// user's data.
struct Mutex<T> {
    inner: UnsafeCell<MutexInner>,
    value: UnsafeCell<T>,
}

/// Inner state for the mutex.
struct MutexInner {
    locked: AtomicBool,
    _padding: [u8; 63],
}

impl<T> Mutex<T> {
    /// Create a new mutex in an unlocked state ready for use.
    fn new(t: T) -> Mutex<T> {
        Mutex {
            inner: UnsafeCell::new(MutexInner {
                locked: AtomicBool::new(false),
                _padding: [0u8; 63],
            }),
            value: UnsafeCell::new(t),
        }
    }

    /// Acquire the mutex, blocking the current thread until it is able to do so.
    fn lock(&self) -> MutexGuard<T> {
        // T013-PATCHED [STD-1]: removed the dead `glyim_mutex_lock` extern
        // declaration — the runtime exports no such symbol, and the spin
        // loop below is the actual critical-section entry.
        while self.inner().locked.compare_exchange(false, true, Ordering::Acquire).is_err() {
            // Spin and yield
            thread::yield_now();
        }
        MutexGuard { mutex: self }
    }

    /// Attempt to acquire the mutex without blocking.
    fn try_lock(&self) -> Option<MutexGuard<T>> {
        if self.inner().locked.compare_exchange(false, true, Ordering::Acquire).is_ok() {
            Option::Some(MutexGuard { mutex: self })
        } else {
            Option::None
        }
    }

    /// Returns a mutable reference to the underlying data.
    fn get_mut(&mut self) -> &mut T {
        // T013-PATCHED [STD-1]: read through the real value field instead
        // of reinterpreting the lock's inner state as `T`.
        // SAFETY: we have `&mut self`, so no other references exist.
        unsafe { &mut *self.value.get() }
    }

    /// Consume the mutex, returning the underlying data.
    fn into_inner(self) -> T {
        // SAFETY: the mutex is consumed, so no other references exist.
        self.value.into_inner()
    }

    fn inner(&self) -> &MutexInner {
        // SAFETY: the inner is always valid
        unsafe { &*self.inner.get() }
    }
}

/// An RAII implementation of a "scoped lock" of a mutex.
struct MutexGuard<'a, T> {
    mutex: &'a Mutex<T>,
}

impl<T> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        self.mutex.inner().locked.store(false, Ordering::Release);
    }
}

impl<T> Deref for MutexGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // T013-PATCHED [STD-1]: read through the value field, not through
        // the lock state.
        // SAFETY: we hold the lock; no other reference can access `value`.
        unsafe { &*self.mutex.value.get() }
    }
}

impl<T> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: we hold the lock; no other reference can access `value`.
        unsafe { &mut *self.mutex.value.get() }
    }
}

/// A reader-writer lock, allowing multiple readers or a single writer.
///
/// T013-PATCHED [STD-1]: like `Mutex`, the protected `T` is stored in a
/// dedicated `value` field so guards never reinterpret lock state as data.
struct RwLock<T> {
    inner: UnsafeCell<RwLockInner>,
    value: UnsafeCell<T>,
}

/// Unsampled lock state for an `RwLock<T>`: reader count and writer flag.
struct RwLockInner {
    read_count: AtomicUsize,
    write_locked: AtomicBool,
}

impl<T> RwLock<T> {
    /// Create a new RwLock in an unlocked state.
    fn new(t: T) -> RwLock<T> {
        RwLock {
            inner: UnsafeCell::new(RwLockInner {
                read_count: AtomicUsize::new(0),
                write_locked: AtomicBool::new(false),
            }),
            value: UnsafeCell::new(t),
        }
    }

    /// Lock this rwlock with shared read access.
    fn read(&self) -> RwLockReadGuard<T> {
        while self.inner().write_locked.load(Ordering::Acquire) {
            thread::yield_now();
        }
        self.inner().read_count.fetch_add(1, Ordering::Acquire);
        RwLockReadGuard { lock: self }
    }

    /// Lock this rwlock with exclusive write access.
    fn write(&self) -> RwLockWriteGuard<T> {
        while self.inner().write_locked.compare_exchange(false, true, Ordering::Acquire).is_err() {
            thread::yield_now();
        }
        while self.inner().read_count.load(Ordering::Acquire) > 0 {
            thread::yield_now();
        }
        RwLockWriteGuard { lock: self }
    }

    /// Attempt to acquire a read lock without blocking.
    fn try_read(&self) -> Option<RwLockReadGuard<T>> {
        if self.inner().write_locked.load(Ordering::Acquire) {
            return Option::None;
        }
        self.inner().read_count.fetch_add(1, Ordering::Acquire);
        if self.inner().write_locked.load(Ordering::Acquire) {
            self.inner().read_count.fetch_sub(1, Ordering::Release);
            return Option::None;
        }
        Option::Some(RwLockReadGuard { lock: self })
    }

    /// Attempt to acquire a write lock without blocking.
    fn try_write(&self) -> Option<RwLockWriteGuard<T>> {
        if self.inner().write_locked.compare_exchange(false, true, Ordering::Acquire).is_err() {
            return Option::None;
        }
        if self.inner().read_count.load(Ordering::Acquire) > 0 {
            self.inner().write_locked.store(false, Ordering::Release);
            return Option::None;
        }
        Option::Some(RwLockWriteGuard { lock: self })
    }

    fn inner(&self) -> &RwLockInner {
        unsafe { &*self.inner.get() }
    }
}

/// RAII structure used to release the shared read access of a lock when dropped.
struct RwLockReadGuard<'a, T> {
    lock: &'a RwLock<T>,
}

impl<T> Drop for RwLockReadGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.inner().read_count.fetch_sub(1, Ordering::Release);
    }
}

impl<T> Deref for RwLockReadGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // T013-PATCHED [STD-1]
        // SAFETY: we hold a read lock; the value is initialized and will
        // not be mutated while we hold it.
        unsafe { &*self.lock.value.get() }
    }
}

/// RAII structure used to release the exclusive write access of a lock when dropped.
struct RwLockWriteGuard<'a, T> {
    lock: &'a RwLock<T>,
}

impl<T> Drop for RwLockWriteGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.inner().write_locked.store(false, Ordering::Release);
    }
}

impl<T> Deref for RwLockWriteGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // T013-PATCHED [STD-1]
        // SAFETY: we hold the write lock exclusively.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for RwLockWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: we hold the write lock exclusively.
        unsafe { &mut *self.lock.value.get() }
    }
}

/// A synchronization primitive which can be used to run a one-time initialization.
struct OnceLock {
    state: AtomicU8,
}

impl OnceLock {
    /// Create a new `OnceLock` value.
    fn new() -> OnceLock {
        OnceLock {
            state: AtomicU8::new(0),
        }
    }

    /// Perform the initialization exactly once.
    fn call_once<F>(&self, f: F)
    where
        F: FnOnce(),
    {
        if self.state.compare_exchange(0, 1, Ordering::Acquire).is_ok() {
            f();
            self.state.store(2, Ordering::Release);
        } else {
            while self.state.load(Ordering::Acquire) == 1 {
                thread::yield_now();
            }
        }
    }
}

/// A primitive for signaling between threads.
///
/// T015-PATCHED-G [STD-3]: `Condvar` now wraps a runtime-allocated
/// `std::sync::Condvar` handle. The previous implementation tracked only a
/// waiter count and never actually woke anyone — `notify_one`/`notify_all`
/// decremented a counter while `wait` called `thread::park()`, so every
/// waiter blocked forever. Waits and notifies now route through the
/// runtime's real condvar.
struct Condvar {
    id: usize,
}

impl Condvar {
    /// Create a new condition variable.
    fn new() -> Condvar {
        extern "C" {
            fn glyim_condvar_new() -> usize;
        }
        Condvar { id: unsafe { glyim_condvar_new() } }
    }

    /// Block the current thread until this condition variable receives a notification.
    fn wait(&self, mutex_guard: MutexGuard<()>) {
        extern "C" {
            fn glyim_condvar_wait(id: usize) -> i32;
        }
        // The .g `MutexGuard` is a spin lock; the runtime condvar uses its
        // own internal mutex, so the two cannot be atomically joined. Drop
        // the caller's guard, then block on the runtime condvar.
        drop(mutex_guard);
        unsafe {
            glyim_condvar_wait(self.id);
        }
    }

    /// Wake up one blocked thread on this condvar.
    fn notify_one(&self) {
        extern "C" {
            fn glyim_condvar_notify_one(id: usize) -> i32;
        }
        unsafe {
            glyim_condvar_notify_one(self.id);
        }
    }

    /// Wake up all blocked threads on this condvar.
    fn notify_all(&self) {
        extern "C" {
            fn glyim_condvar_notify_all(id: usize) -> i32;
        }
        unsafe {
            glyim_condvar_notify_all(self.id);
        }
    }
}

/// A synchronization barrier enabling multiple threads to synchronize the beginning
/// of some computation.
struct Barrier {
    count: usize,
    arrived: AtomicUsize,
    generation: AtomicUsize,
}

impl Barrier {
    /// Create a new barrier that can block a given number of threads.
    fn new(count: usize) -> Barrier {
        Barrier {
            count,
            arrived: AtomicUsize::new(0),
            generation: AtomicUsize::new(0),
        }
    }

    /// Block until all threads have rendezvoused here.
    fn wait(&self) -> BarrierWaitResult {
        let gen = self.generation.load(Ordering::Acquire);
        let n = self.arrived.fetch_add(1, Ordering::Acquire) + 1;
        if n == self.count {
            self.arrived.store(0, Ordering::Release);
            self.generation.fetch_add(1, Ordering::Release);
            BarrierWaitResult { is_leader: true }
        } else {
            while self.generation.load(Ordering::Acquire) == gen {
                thread::yield_now();
            }
            BarrierWaitResult { is_leader: false }
        }
    }
}

/// Result returned by `Barrier::wait`.
struct BarrierWaitResult {
    is_leader: bool,
}

impl BarrierWaitResult {
    /// Returns `true` if this thread is the "leader".
    fn is_leader(&self) -> bool {
        self.is_leader
    }
}

/// An atomic boolean value.
///
/// T014-PATCHED-G [STD-2]: all operations delegate to genuine atomics in
/// the runtime (`std::sync::atomic`). The previous implementations were
/// load-then-store sequences — `compare_exchange` and `fetch_*` were racy,
/// so `Mutex::lock`'s spin loop could let two threads enter the critical
/// section simultaneously.
struct AtomicBool {
    v: UnsafeCell<u8>,
}

impl AtomicBool {
    /// Create a new `AtomicBool`.
    fn new(v: bool) -> AtomicBool {
        AtomicBool {
            v: UnsafeCell::new(if v { 1 } else { 0 }),
        }
    }

    /// Load the value.
    fn load(&self, _order: Ordering) -> bool {
        extern "C" {
            fn glyim_atomic_u8_load(ptr: *const u8) -> u8;
        }
        let raw = unsafe { glyim_atomic_u8_load(self.v.get() as *const u8) };
        raw != 0
    }

    /// Store the value.
    fn store(&self, val: bool, _order: Ordering) {
        extern "C" {
            fn glyim_atomic_u8_store(ptr: *mut u8, val: u8);
        }
        unsafe { glyim_atomic_u8_store(self.v.get(), if val { 1 } else { 0 }) };
    }

    /// Compare and exchange.
    ///
    /// Returns `Ok(new)` if the swap succeeded, `Err(prev)` otherwise.
    fn compare_exchange(&self, current: bool, new: bool, _order: Ordering) -> Result<bool, bool> {
        extern "C" {
            fn glyim_atomic_u8_cas(ptr: *mut u8, expected: u8, new: u8) -> u8;
        }
        let prev = unsafe {
            glyim_atomic_u8_cas(self.v.get(), if current { 1 } else { 0 }, if new { 1 } else { 0 })
        };
        if prev == (if current { 1 } else { 0 }) {
            Result::Ok(new)
        } else {
            Result::Err(prev != 0)
        }
    }
}

/// An atomic usize value.
struct AtomicUsize {
    v: UnsafeCell<usize>,
}

impl AtomicUsize {
    /// Create a new `AtomicUsize`.
    fn new(v: usize) -> AtomicUsize {
        AtomicUsize { v: UnsafeCell::new(v) }
    }

    /// Load the value.
    fn load(&self, _order: Ordering) -> usize {
        extern "C" {
            fn glyim_atomic_usize_load(ptr: *const usize) -> usize;
        }
        unsafe { glyim_atomic_usize_load(self.v.get() as *const usize) }
    }

    /// Store the value.
    fn store(&self, val: usize, _order: Ordering) {
        extern "C" {
            fn glyim_atomic_usize_store(ptr: *mut usize, val: usize);
        }
        unsafe { glyim_atomic_usize_store(self.v.get(), val) };
    }

    /// Increment and return the previous value.
    fn fetch_add(&self, val: usize, _order: Ordering) -> usize {
        extern "C" {
            fn glyim_atomic_usize_fetch_add(ptr: *mut usize, val: usize) -> usize;
        }
        unsafe { glyim_atomic_usize_fetch_add(self.v.get(), val) }
    }

    /// Decrement and return the previous value.
    fn fetch_sub(&self, val: usize, _order: Ordering) -> usize {
        extern "C" {
            fn glyim_atomic_usize_fetch_sub(ptr: *mut usize, val: usize) -> usize;
        }
        unsafe { glyim_atomic_usize_fetch_sub(self.v.get(), val) }
    }
}

/// An atomic u8 value.
struct AtomicU8 {
    v: UnsafeCell<u8>,
}

impl AtomicU8 {
    /// Create a new `AtomicU8`.
    fn new(v: u8) -> AtomicU8 {
        AtomicU8 { v: UnsafeCell::new(v) }
    }

    /// Load the value.
    fn load(&self, _order: Ordering) -> u8 {
        extern "C" {
            fn glyim_atomic_u8_load(ptr: *const u8) -> u8;
        }
        unsafe { glyim_atomic_u8_load(self.v.get() as *const u8) }
    }

    /// Store the value.
    fn store(&self, val: u8, _order: Ordering) {
        extern "C" {
            fn glyim_atomic_u8_store(ptr: *mut u8, val: u8);
        }
        unsafe { glyim_atomic_u8_store(self.v.get(), val) };
    }

    /// Compare and exchange.
    fn compare_exchange(&self, current: u8, new: u8, _order: Ordering) -> Result<u8, u8> {
        extern "C" {
            fn glyim_atomic_u8_cas(ptr: *mut u8, expected: u8, new: u8) -> u8;
        }
        let prev = unsafe { glyim_atomic_u8_cas(self.v.get(), current, new) };
        if prev == current {
            Result::Ok(new)
        } else {
            Result::Err(prev)
        }
    }
}

/// Atomic ordering.
enum Ordering {
    Relaxed,
    Release,
    Acquire,
    AcqRel,
    SeqCst,
}

/// A wrapper type for mutually exclusive access to the inner value.
struct Exclusive<T> {
    inner: T,
}

impl<T> Exclusive<T> {
    /// Create a new `Exclusive`.
    fn new(t: T) -> Exclusive<T> {
        Exclusive { inner: t }
    }

    /// Get a reference to the inner value.
    fn get_mut(&mut self) -> &mut T {
        &mut self.inner
    }

    /// Unwrap the inner value.
    fn into_inner(self) -> T {
        self.inner
    }
}

/// An `Arc` (atomically reference counted) smart pointer.
struct Arc<T> {
    ptr: *const ArcInner<T>,
}

/// Heap allocation backing an `Arc<T>`: strong and weak reference counts
/// plus the shared value they guard.
struct ArcInner<T> {
    strong: AtomicUsize,
    weak: AtomicUsize,
    data: T,
}

impl<T> Arc<T> {
    /// Construct a new `Arc<T>`.
    fn new(data: T) -> Arc<T> {
        let inner = Box::new(ArcInner {
            strong: AtomicUsize::new(1),
            weak: AtomicUsize::new(1),
            data,
        });
        Arc { ptr: Box::into_raw(inner) }
    }

    /// Get the number of strong references.
    fn strong_count(&self) -> usize {
        unsafe { (*self.ptr).strong.load(Ordering::SeqCst) }
    }
}

impl<T> Clone for Arc<T> {
    fn clone(&self) -> Arc<T> {
        unsafe { (*self.ptr).strong.fetch_add(1, Ordering::SeqCst) };
        Arc { ptr: self.ptr }
    }
}

impl<T> Drop for Arc<T> {
    fn drop(&mut self) {
        unsafe {
            if (*self.ptr).strong.fetch_sub(1, Ordering::SeqCst) == 1 {
                // Last strong reference; decrement weak and maybe free
                if (*self.ptr).weak.fetch_sub(1, Ordering::SeqCst) == 1 {
                    let _ = Box::from_raw(self.ptr as *mut ArcInner<T>);
                }
            }
        }
    }
}

impl<T> Deref for Arc<T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &(*self.ptr).data }
    }
}
