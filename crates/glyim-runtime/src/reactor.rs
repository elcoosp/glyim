//! A minimal single-reactor-thread I/O readiness dispatcher (plan §P2-2).
//!
//! The reactor owns one `mio::Poll` running on a dedicated background thread.
//! Callers register a non-blocking file descriptor together with the [`Waker`]
//! that should be signalled when the fd becomes readable (or writable, per the
//! registered `Interest`). The background thread blocks in `poll.poll(...)` and,
//! on each readiness event, marks the associated slot and calls the waker so the
//! executor's parked thread is released instead of busy-spinning.
//!
//! Two registration paths are supported:
//! * [`Reactor::register`] takes ownership of a `mio::Source` (used by Rust-side
//!   async tests and futures).
//! * [`Reactor::register_fd`] takes a raw fd + an executor thread id and wakes
//!   that thread via `glyim_thread_unpark` on readiness. This is the bridge the
//!   `.g` async socket futures use: on first `poll` they set the fd non-blocking,
//!   call `glyim_reactor_register(fd, interest, current_thread_id)`, and return
//!   `Pending`; the reactor wakes the executor thread when mio reports readiness.

use rustc_hash::FxHashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use mio::{Interest, Token, event::Source};
#[cfg(unix)]
use std::os::unix::io::FromRawFd;

use crate::async_runtime::Waker;
use crate::lock_recover;

/// A type the reactor can register with `mio::Poll` and drive to readiness.
///
/// `mio::Source` is object-unsafe (its `register` takes `&mut self` with a
/// fixed signature), so we wrap it in a small trait the reactor thread uses to
/// hand the source to `Poll::registry().register` with the right `Interest`.
trait Register: Send {
    fn register_with(
        &mut self,
        poll: &mut mio::Poll,
        token: Token,
        interest: Interest,
    ) -> std::io::Result<()>;
}

impl<S: Source + Send> Register for S {
    fn register_with(
        &mut self,
        poll: &mut mio::Poll,
        token: Token,
        interest: Interest,
    ) -> std::io::Result<()> {
        poll.registry().register(self, token, interest)
    }
}

/// Commands sent from the executor thread to the reactor thread.
enum Command {
    /// Register `source` under `token` for `interest`; on readiness call the
    /// slot's waker (created in `register`).
    Register {
        token: usize,
        source: Box<dyn Register + Send>,
        interest: Interest,
    },
    /// Register a raw fd for `interest`; on readiness wake executor `thread_id`
    /// via `glyim_thread_unpark` (the `.g` async `Future`/`Waker` model).
    RegisterFd {
        token: usize,
        fd: i32,
        interest: Interest,
        thread_id: usize,
    },
    /// Stop the reactor thread.
    Shutdown,
}

struct Slot {
    waker: Waker,
    /// Set by the reactor thread the moment an event is seen, so a re-poll
    /// that races the waker is still correct.
    ready: Arc<AtomicBool>,
}

/// The reactor: a background thread plus the shared registration table.
pub struct Reactor {
    tx: Sender<Command>,
    next_token: Mutex<usize>,
    slots: Arc<Mutex<FxHashMap<usize, Slot>>>,
    /// Owned registered sources, kept alive for the reactor's lifetime. Dropping
    /// a mio `Source` deregisters its fd from kqueue, so the source MUST outlive
    /// the registration — hence it is stored here (and removed on `deregister`).
    sources: Arc<Mutex<FxHashMap<usize, Box<dyn Register + Send>>>>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Wakes the reactor thread's blocking `poll`. `Drop` must fire this after
    /// sending `Shutdown`, or the thread stays parked in `poll.poll(.., None)`
    /// and `join()` deadlocks (reactor tests hung for 26s and were SIGTERM'd).
    wake: Option<mio::Waker>,
}

impl Reactor {
    /// Start the reactor background thread.
    pub fn new() -> std::io::Result<Arc<Reactor>> {
        let (tx, rx) = channel::<Command>();
        let slots: Arc<Mutex<FxHashMap<usize, Slot>>> = Arc::new(Mutex::new(FxHashMap::default()));
        let slots_bg = slots.clone();
        let sources: Arc<Mutex<FxHashMap<usize, Box<dyn Register + Send>>>> =
            Arc::new(Mutex::new(FxHashMap::default()));
        let sources_bg = sources.clone();

        // Poll + waker are created here so `Drop` can interrupt the background
        // thread's blocking `poll.poll(.., None)` during shutdown.
        let poll = mio::Poll::new().map_err(std::io::Error::other)?;
        let waker =
            mio::Waker::new(poll.registry(), Token(usize::MAX)).map_err(std::io::Error::other)?;

        let handle = std::thread::Builder::new()
            .name("glyim-io-reactor".to_string())
            .spawn(move || run_reactor(rx, slots_bg, sources_bg, poll))
            .map_err(std::io::Error::other)?;

        Ok(Arc::new(Reactor {
            tx,
            next_token: Mutex::new(0),
            slots,
            sources,
            join: Mutex::new(Some(handle)),
            wake: Some(waker),
        }))
    }

    /// Register `source` for `interest`; `waker` is signalled on the next event.
    /// Returns a token the caller keeps to `deregister` later.
    pub fn register<S: Source + Send + 'static>(
        self: &Arc<Self>,
        source: S,
        waker: Waker,
        interest: Interest,
    ) -> std::io::Result<usize> {
        let mut nt = lock_recover(&self.next_token);
        *nt += 1;
        let token = *nt;
        lock_recover(&self.slots).insert(
            token,
            Slot {
                waker: waker.clone(),
                ready: Arc::new(AtomicBool::new(false)),
            },
        );
        self.tx
            .send(Command::Register {
                token,
                source: Box::new(source),
                interest,
            })
            .map_err(|_| std::io::Error::other("reactor closed"))?;
        if let Some(w) = &self.wake {
            let _ = w.wake();
        }
        Ok(token)
    }

    /// Register a raw, already-non-blocking fd for `interest`, waking the
    /// executor thread `thread_id` (via `glyim_thread_unpark`) when it becomes
    /// ready. Returns a token usable with [`Reactor::deregister`].
    ///
    /// Unlike [`Reactor::register`], this borrows the fd only for registration
    /// (via `mio::net::TcpStream::from_raw_fd`) and stores the resulting source
    /// in `sources` so it stays registered for the reactor's lifetime. This is
    /// the bridge the `.g` async socket futures use.
    pub fn register_fd(&self, fd: i32, interest: Interest, thread_id: usize) -> usize {
        let mut nt = lock_recover(&self.next_token);
        *nt += 1;
        let token = *nt;
        lock_recover(&self.slots).insert(
            token,
            Slot {
                waker: Waker::new(),
                ready: Arc::new(AtomicBool::new(false)),
            },
        );
        self.tx
            .send(Command::RegisterFd {
                token,
                fd,
                interest,
                thread_id,
            })
            .ok();
        if let Some(w) = &self.wake {
            let _ = w.wake();
        }
        token
    }

    /// Remove a previously registered fd: clears the slot bookkeeping AND drops
    /// the owned source (which deregisters it from kqueue).
    pub fn deregister(&self, token: usize) {
        lock_recover(&self.slots).remove(&token);
        lock_recover(&self.sources).remove(&token);
    }

    /// Has `token`'s fd had a readiness event since the last clear?
    pub fn take_ready(&self, token: usize) -> bool {
        self.slots
            .lock()
            .unwrap()
            .get(&token)
            .map(|s| s.ready.swap(false, Ordering::AcqRel))
            .unwrap_or(false)
    }

    /// Lazily-started process-wide reactor singleton. The `.g` async runtime
    /// registers fds here so a single background thread drives all I/O.
    pub fn global() -> Arc<Reactor> {
        static GLOBAL: std::sync::OnceLock<Arc<Reactor>> = std::sync::OnceLock::new();
        GLOBAL
            .get_or_init(|| {
                // If the reactor can't start (no kqueue/epoll), fall back to a
                // minimal inert reactor (no background thread). Async I/O would
                // then rely on the executor's poll-timeout to make progress —
                // the pre-reactor behavior.
                Reactor::new().unwrap_or_else(|_| {
                    let (tx, _rx) = channel::<Command>();
                    Arc::new(Reactor {
                        tx,
                        next_token: Mutex::new(0),
                        slots: Arc::new(Mutex::new(FxHashMap::default())),
                        sources: Arc::new(Mutex::new(FxHashMap::default())),
                        join: Mutex::new(None),
                        wake: None,
                    })
                })
            })
            .clone()
    }
}

impl Drop for Reactor {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        // Interrupt the blocking `poll.poll(.., None)` so the reactor thread
        // observes `Shutdown`; without this `join()` below deadlocks whenever
        // no I/O event is pending (reactor_* tests hung for 26s and were
        // SIGTERM'd by nextest).
        if let Some(w) = &self.wake {
            let _ = w.wake();
        }
        if let Some(h) = lock_recover(&self.join).take() {
            let _ = h.join();
        }
    }
}

fn run_reactor(
    rx: Receiver<Command>,
    slots: Arc<Mutex<FxHashMap<usize, Slot>>>,
    sources: Arc<Mutex<FxHashMap<usize, Box<dyn Register + Send>>>>,
    mut poll: mio::Poll,
) {
    // Dedicated wake token (plan §1.6): a `mio::Waker` lets the executor thread
    // immediately unblock `poll()` whenever a new registration (or shutdown)
    // is sent, instead of waiting up to 50ms on a fixed poll timeout. Distinct
    // from any slot token, which start at 1 (see `next_token`).
    let wake_token = Token(usize::MAX);
    // Map mio tokens -> our slot tokens.
    let mut mio_to_slot: FxHashMap<Token, usize> = FxHashMap::default();
    // For fds registered via `RegisterFd`, the executor thread to unpark on
    // readiness (the `.g` waker model resumes by thread id, not by Rust Waker).
    let fd_thread: Arc<Mutex<FxHashMap<usize, usize>>> = Arc::new(Mutex::new(FxHashMap::default()));
    let mut events = mio::Events::with_capacity(1024);
    let mut pending_commands = false;

    loop {
        // Drain any pending registration commands.
        while let Ok(cmd) = rx.try_recv() {
            pending_commands = true;
            match cmd {
                Command::Shutdown => return,
                Command::Register {
                    token,
                    source,
                    interest,
                    ..
                } => {
                    let mt = Token(token);
                    // Keep the source alive for the reactor's lifetime (dropping a
                    // mio `Source` deregisters its fd from kqueue).
                    lock_recover(&sources).insert(token, source);
                    if let Some(src) = lock_recover(&sources).get_mut(&token) {
                        let _ = src.register_with(&mut poll, mt, interest);
                    }
                    mio_to_slot.insert(mt, token);
                }
                Command::RegisterFd {
                    token,
                    fd,
                    interest,
                    thread_id,
                } => {
                    let mt = Token(token);
                    // Wrap the raw fd in a mio TcpStream and keep it alive in
                    // `sources` so the fd stays registered. The caller must have
                    // already put the fd in non-blocking mode.
                    #[cfg(unix)]
                    let src = unsafe { mio::net::TcpStream::from_raw_fd(fd) };
                    #[cfg(windows)]
                    let src = {
                        use std::os::windows::io::FromRawSocket;
                        // SAFETY: caller guarantees `fd` bits are a valid
                        // socket handle (truncated through u32, as handles fit).
                        unsafe { mio::net::TcpStream::from_raw_socket(fd as u32 as u64) }
                    };
                    #[cfg(not(any(unix, windows)))]
                    {
                        continue;
                    }
                    lock_recover(&sources).insert(token, Box::new(src));
                    if let Some(s) = lock_recover(&sources).get_mut(&token) {
                        let _ = s.register_with(&mut poll, mt, interest);
                    }
                    mio_to_slot.insert(mt, token);
                    lock_recover(&fd_thread).insert(token, thread_id);
                }
            }
        }

        // Block for readiness. With a `mio::Waker` registered, a `poll.poll()`
        // with no timeout returns immediately when the executor sends a
        // registration (or shutdown) — no 50ms latency tax, no idle busy-poll
        // (plan §1.6). The wake is only needed when we actually drained a
        // command this iteration; otherwise `poll` blocks until real I/O fires.
        if pending_commands {
            pending_commands = false;
        }
        // Bounded timeout: defense-in-depth so Shutdown is observed even if
        // the waker is unavailable (inert-reactor fallback, exotic platform).
        // `Reactor::register`/`register_fd`/`drop` call `wake()` to unblock
        // this poll immediately on new commands.
        if poll
            .poll(&mut events, Some(std::time::Duration::from_millis(100)))
            .is_err()
        {
            continue;
        }
        for event in events.iter() {
            if event.token() == wake_token {
                // Spurious wake to re-check the command channel; loop back.
                continue;
            }
            if let Some(&slot_token) = mio_to_slot.get(&event.token()) {
                if let Some(slot) = lock_recover(&slots).get(&slot_token) {
                    slot.ready.store(true, Ordering::Release);
                    slot.waker.wake();
                }
                // For fd-based registrations, wake the executor thread directly
                // (the `.g` async model resumes by thread id via unpark).
                if let Some(tid) = lock_recover(&fd_thread).get(&slot_token).copied() {
                    unsafe { glyim_thread_unpark(tid) };
                }
            }
        }
        // NOTE: there used to be a `if matches!(rx.try_recv(), Ok(Shutdown))
        // { return; }` check here. That is a bug: `try_recv` *removes* an item
        // from the channel, so a `Command::RegisterFd` that arrived between the
        // `poll` above and this line was popped and silently dropped — the fd
        // was never registered, readiness was never detected, and
        // `reactor_fd_registration_detects_readiness` failed intermittently
        // under load. The drain loop at the top of this `loop` already handles
        // `Command::Shutdown` (it `return`s), so the tail check was redundant
        // as well as harmful. Loop back and let the top of the loop drain.
    }
}

unsafe extern "C" {
    fn glyim_thread_unpark(id: usize);
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point used by the `.g` async runtime. Registers `fd` (which must
/// already be in non-blocking mode) for `interest` (1=READ, 2=WRITE, 3=BOTH)
/// and wakes the executor thread `thread_id` (via `glyim_thread_unpark`) when
/// the fd becomes ready. Returns a token to pass to `glyim_reactor_deregister`.
pub unsafe extern "C" fn glyim_reactor_register(fd: i32, interest: u32, thread_id: usize) -> usize {
    let interest = match interest {
        1 => Interest::READABLE,
        2 => Interest::WRITABLE,
        3 => Interest::READABLE | Interest::WRITABLE,
        _ => Interest::READABLE,
    };
    Reactor::global().register_fd(fd, interest, thread_id)
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point. Removes a previously-registered fd from the reactor.
pub unsafe extern "C" fn glyim_reactor_deregister(token: usize) {
    Reactor::global().deregister(token);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reactor_wakes_on_socket_readable() {
        // A plain std listener + peer, but the watched socket is wrapped by mio
        // via `from_std` so the reactor owns a real `mio::Source` fd.
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = std_listener.local_addr().unwrap();

        // Peer writes data to the connection.
        let mut peer = std::net::TcpStream::connect(addr).unwrap();
        let (accepted, _peer_addr) = std_listener.accept().unwrap();
        accepted.set_nonblocking(true).expect("set non-blocking");
        let client = mio::net::TcpStream::from_std(accepted);

        let reactor = Reactor::new().expect("reactor starts");
        let token = reactor
            .register(client, Waker::new(), Interest::READABLE)
            .expect("register fd");

        // Nothing written yet -> not ready.
        assert!(!reactor.take_ready(token));

        peer.write_all(b"hello world").unwrap();
        peer.flush().unwrap();

        // Poll via the reactor thread until readiness (up to ~1s).
        let mut ready = false;
        for _ in 0..20 {
            if reactor.take_ready(token) {
                ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ready, "reactor must signal readability");

        drop(reactor);
        let _ = _peer_addr;
    }

    // The raw-fd registration path is a POSIX interface (`fd: i32`); on
    // Windows the same FFI entry compiles via the raw-socket shim but this
    // test constructs the fd with `IntoRawFd`, which is unix-only.
    #[test]
    #[cfg(unix)]
    fn reactor_fd_registration_detects_readiness() {
        // Verify the fd-based registration path that the `.g` async futures use:
        // register a raw fd (interest=READABLE) and confirm the reactor reports
        // readiness when a peer writes to it. On readiness the reactor also calls
        // `glyim_thread_unpark(thread_id)` to wake the `.g` executor — the same
        // wake mechanism `task::block_on` relies on.
        #[cfg(unix)]
        use std::os::unix::io::IntoRawFd;

        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = std_listener.local_addr().unwrap();
        let mut peer = std::net::TcpStream::connect(addr).unwrap();
        let (accepted, _pa) = std_listener.accept().unwrap();
        accepted.set_nonblocking(true).expect("set non-blocking");
        let fd = accepted.into_raw_fd();

        let reactor = Reactor::new().expect("reactor starts");
        // `thread_id` is the executor thread the reactor will unpark on readiness;
        // any non-zero ThreadStore id is accepted here (the wake itself is covered
        // by the runtime's thread tests). We use the current thread's id.
        unsafe extern "C" {
            fn glyim_thread_current_id() -> usize;
        }
        let thread_id = unsafe { glyim_thread_current_id() };
        let token = reactor.register_fd(fd, Interest::READABLE, thread_id);

        // Give the reactor thread a moment to process the registration command
        // before the peer writes, so the fd is watched when data arrives.
        std::thread::sleep(std::time::Duration::from_millis(50));

        // Write from the peer so the fd becomes readable.
        peer.write_all(b"ping").unwrap();
        peer.flush().unwrap();

        // The reactor must detect readiness on the registered fd.
        let mut ok = false;
        for _ in 0..40 {
            if reactor.take_ready(token) {
                ok = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ok, "reactor must detect readiness on the registered fd");
        reactor.deregister(token);
        drop(reactor);
        let _ = _pa;
    }

    #[test]
    fn reactor_unpark_wakes_executor_thread() {
        // Verify the wake primitive the reactor uses on fd readiness:
        // `glyim_thread_unpark(id)` must release a thread parked via the glyim
        // thread bridge. This is what makes `.g` async I/O resume without spinning.
        use std::sync::Arc as StdArc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let woken = StdArc::new(AtomicBool::new(false));
        let woken_bg = woken.clone();
        unsafe extern "C" {
            fn glyim_thread_spawn(f: extern "C" fn(*mut u8), arg: *mut u8) -> usize;
            fn glyim_thread_unpark(id: usize);
        }
        extern "C" fn exec_entry(arg: *mut u8) {
            let w = unsafe { &*(arg as *const AtomicBool) };
            // Park; the test will unpark this thread via glyim_thread_unpark.
            std::thread::park();
            w.store(true, Ordering::SeqCst);
        }
        let exec_id =
            unsafe { glyim_thread_spawn(exec_entry, &*woken_bg as *const AtomicBool as *mut u8) };
        assert!(exec_id != 0, "executor must spawn with a ThreadStore id");

        // Unpark via the same id the reactor would use.
        unsafe { glyim_thread_unpark(exec_id) };

        // The executor should have been released and set the flag.
        let mut ok = false;
        for _ in 0..40 {
            if woken.load(Ordering::SeqCst) {
                ok = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            ok,
            "glyim_thread_unpark must release the spawned executor thread"
        );
    }
}
