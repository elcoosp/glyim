//! Runtime support: memory allocation, panic handling, drop glue, ABI stubs,
//! networking, threading, time, environment variables, and process management.
//!
//! This crate provides the low-level FFI interface used by generated code:
//! - Memory: `glyim_alloc`, `glyim_dealloc`, `glyim_drop_in_place`
//! - Panic: `glyim_panic`
//! - Environment: `glyim_env_var`, `glyim_env_set_var`, `glyim_env_remove_var`,
//!   `glyim_env_args_count`, `glyim_env_args_get`, `glyim_env_current_dir`,
//!   `glyim_env_current_exe`, `glyim_env_home_dir`, `glyim_env_temp_dir`
//! - Process: `glyim_process_spawn`, `glyim_process_wait`, `glyim_process_wait_output`,
//!   `glyim_process_kill`, `glyim_process_exit`, `glyim_process_abort`,
//!   `glyim_process_getpid`, `glyim_process_getppid`
//! - Networking (TCP/UDP): `glyim_net_tcp_connect`, `glyim_net_tcp_bind`,
//!   `glyim_net_tcp_accept`, `glyim_net_tcp_read`, `glyim_net_tcp_write`,
//!   `glyim_net_tcp_local_addr`, `glyim_net_udp_bind`, `glyim_net_udp_send_to`,
//!   `glyim_net_udp_recv_from`, `glyim_net_udp_connect`, `glyim_net_udp_send`,
//!   `glyim_net_udp_recv`
//! - Threading: `glyim_thread_spawn`, `glyim_thread_join`, `glyim_thread_yield`,
//!   `glyim_thread_sleep`, `glyim_thread_park`, `glyim_thread_unpark`,
//!   `glyim_thread_current_id`, `glyim_thread_available_parallelism`
//! - Time: `glyim_time_now_secs`, `glyim_time_now_nanos`,
//!   `glyim_time_system_secs`, `glyim_time_system_nanos`
//! - Memory cleanup: `glyim_free_cstr`
// Stylistic clippy lints suppressed crate-wide (test-noise lints).

pub use glyim_core::abi::ALIGN_MAX;

use rustc_hash::FxHashMap;
use std::alloc::{self, Layout};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, atomic::AtomicUsize};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// FFI string allocation helpers
// ---------------------------------------------------------------------------

/// Type for a drop function pointer passed to `glyim_drop_in_place`.
pub type DropFn = unsafe extern "C" fn(*mut u8);

/// Size of the header prepended to FFI-returned byte buffers.
///
/// The header stores the data length so that `glyim_free_cstr` can
/// reconstruct the full allocation layout without the caller providing a size.
const FFI_STR_HEADER_SIZE: usize = std::mem::size_of::<usize>();

/// Allocate a copy of `data` for return to FFI callers.
///
/// Returns a pointer to the copied data (past an internal header), or null
/// if `data` is empty or allocation fails. The returned pointer **must** be
/// freed with `glyim_free_cstr`.
pub(crate) fn alloc_ffi_bytes(data: &[u8]) -> *mut u8 {
    if data.is_empty() {
        return std::ptr::null_mut();
    }
    let total = match FFI_STR_HEADER_SIZE.checked_add(data.len()) {
        Some(t) => t,
        None => return std::ptr::null_mut(),
    };
    let layout = match Layout::from_size_align(total, std::mem::align_of::<usize>()) {
        Ok(l) => l,
        Err(_) => return std::ptr::null_mut(),
    };
    // SAFETY: Layout is validated above (non-zero size, valid alignment).
    let ptr = unsafe { alloc::alloc(layout) };
    if ptr.is_null() {
        return ptr;
    }
    // SAFETY: ptr is valid and writable for `total` bytes. We write the
    // data length as a header, then copy the data immediately after it.
    unsafe {
        ptr.cast::<usize>().write(data.len());
        ptr.add(FFI_STR_HEADER_SIZE)
            .copy_from_nonoverlapping(data.as_ptr(), data.len());
    }
    // SAFETY: ptr + FFI_STR_HEADER_SIZE is within the allocated block.
    unsafe { ptr.add(FFI_STR_HEADER_SIZE) }
}

// ---------------------------------------------------------------------------
// Memory allocation
// ---------------------------------------------------------------------------

/// Allocate memory with the given size and alignment.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_alloc(size: usize, align: usize) -> *mut u8 {
    if size == 0 {
        return std::ptr::NonNull::dangling().as_ptr();
    }
    let layout = match Layout::from_size_align(size, align.max(1)) {
        Ok(l) => l,
        Err(_) => return std::ptr::null_mut(),
    };
    unsafe { alloc::alloc(layout) }
}

/// Deallocate memory previously allocated by `glyim_alloc`.
#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_dealloc(ptr: *mut u8, size: usize, align: usize) {
    if size == 0 || ptr.is_null() {
        return;
    }
    let layout = match Layout::from_size_align(size, align.max(1)) {
        Ok(l) => l,
        Err(_) => return,
    };
    unsafe { alloc::dealloc(ptr, layout) }
}

/// Drop a value in place by calling its type-specific destructor.
#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_drop_in_place(ptr: *mut u8, drop_fn: Option<DropFn>) {
    // A null pointer means "no storage to drop" — calling the destructor
    // with it would be UB for any non-zero-sized type. Codegen passes a
    // non-null dangling address for zero-sized types (which have no storage
    // but do have a destructor), so this guard stays as a safety net.
    if ptr.is_null() {
        return;
    }
    if let Some(drop) = drop_fn {
        unsafe { drop(ptr) }
    }
}

/// Acquire `m`, recovering the guard if the mutex was poisoned.
///
/// A poisoned mutex means some thread panicked while holding it. In a
/// compiler runtime the data behind these locks is a plain `FxHashMap` of
/// handles (TCP streams, UDP sockets, thread infos) — a mid-panic state can
/// at worst be a missing or stale entry, never a torn allocation — so the
/// safe response is to recover the guard and keep going rather than
/// cascading a second panic out of every subsequent FFI call. (An
/// `.unwrap()` on `lock()` does exactly the wrong thing here: one panic
/// poisons the mutex, and every later `lock().unwrap()` panics too.)
fn lock_recover<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Panic handler for the runtime.
///
/// Exits with code 101 — the same exit code a Rust panic produces, and the
/// same code `glyim-mir-interp` reports for an `InterpError`. Panics used
/// to call `std::process::abort()`, which raises SIGABRT/SIGTRAP: the exit
/// status observed by the shell is then 134/133 rather than 101, so the
/// same program's exit code differed between the LLVM and interpreter
/// backends (`run-fail` fixtures declare `exit-code: 101` and only passed
/// because the run-fail corpus executes through the interpreter).
///
/// The message is written to stderr before exiting so a panicking program
/// is not silent.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_panic(msg: *const u8, len: usize) -> ! {
    use std::io::Write as _;
    let payload: &[u8] = if msg.is_null() || len == 0 {
        b"panic"
    } else {
        // SAFETY: the caller (codegen's `panic_call` / `assert_panic`
        // lowering) passes a pointer to a `str` literal it emitted with
        // exactly `len` bytes of readable data.
        unsafe { std::slice::from_raw_parts(msg, len) }
    };
    let stderr = std::io::stderr();
    let mut lock = stderr.lock();
    let _ = lock.write_all(b"thread 'main' panicked: ");
    let _ = lock.write_all(payload);
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
    std::process::exit(101)
}

/// Free a byte buffer previously returned by an environment or process FFI function.
///
/// # Safety
///
/// - `ptr` must have been returned by one of the FFI functions that allocate
///   output buffers (e.g. `glyim_env_var`, `glyim_env_current_dir`, etc.)
/// - `ptr` must not have been already freed
/// - Passing a null pointer is safe and results in a no-op
#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_free_cstr(ptr: *mut u8) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: ptr was returned by alloc_ffi_bytes, so the base allocation
    // starts at ptr - FFI_STR_HEADER_SIZE and the header contains the data
    // length, allowing us to reconstruct the full layout for dealloc.
    unsafe {
        let base = ptr.sub(FFI_STR_HEADER_SIZE);
        let len = base.cast::<usize>().read();
        let total = match FFI_STR_HEADER_SIZE.checked_add(len) {
            Some(t) => t,
            None => return,
        };
        let layout = match Layout::from_size_align(total, std::mem::align_of::<usize>()) {
            Ok(l) => l,
            Err(_) => return,
        };
        alloc::dealloc(base, layout);
    }
}

// ---------------------------------------------------------------------------
// Environment functions
// ---------------------------------------------------------------------------

/// Copy `data` into a caller-provided buffer (the buffer ABI used by
/// `env.g`'s getters), returning the byte count, or `-1` when the buffer
/// is too small or null.
///
/// # Safety
///
/// `buf` must be valid for writes of `cap` bytes (or null).
fn copy_to_buf(data: &[u8], buf: *mut u8, cap: usize) -> isize {
    if buf.is_null() || data.len() > cap {
        return -1;
    }
    // SAFETY: caller guarantees `buf` is valid for `cap` bytes; `data` is
    // a live slice for the duration of the copy.
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), buf, data.len());
    }
    data.len() as isize
}

/// Look up the value of an environment variable.
///
/// On success (variable exists), writes a pointer to a newly allocated buffer
/// containing the variable's value into `*out_ptr` and its byte length into
/// `*out_len`. The buffer must be freed with `glyim_free_cstr`.
///
/// # Returns
/// - `0` on success
/// - `-1` if the variable does not exist
///
/// # Safety
///
/// - `name` must point to valid UTF-8 data of exactly `name_len` bytes
/// - `out_ptr` and `out_len` must be valid, non-null pointers
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_var(
    name: *const u8,
    name_len: usize,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    if name.is_null() || out_ptr.is_null() || out_len.is_null() {
        return -1;
    }
    // SAFETY: Caller guarantees name points to valid UTF-8 data of name_len bytes.
    let name_bytes = unsafe { crate::fs::slice_from_raw_parts(name, name_len) };
    let name_str = match std::str::from_utf8(name_bytes) {
        Ok(s) => s,
        Err(_) => return -1,
    };
    match std::env::var(name_str) {
        Ok(value) => {
            let ptr = alloc_ffi_bytes(value.as_bytes());
            if ptr.is_null() {
                return -1;
            }
            // SAFETY: out_ptr and out_len are guaranteed non-null by the caller.
            unsafe {
                out_ptr.write(ptr);
                out_len.write(value.len());
            }
            0
        }
        Err(_) => -1,
    }
}

/// Buffer-ABI variant of [`glyim_env_var`]: copies the value into the
/// caller's buffer, returning its byte length or `-1` when unset/too small.
///
/// # Safety
///
/// `name` must be valid UTF-8 for `name_len` bytes; `buf` must be valid
/// for writes of `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_var_buf(
    name: *const u8,
    name_len: usize,
    buf: *mut u8,
    cap: usize,
) -> isize {
    if name.is_null() {
        return -1;
    }
    // SAFETY: caller guarantees `name` is valid UTF-8 for `name_len` bytes.
    let name_bytes = unsafe { crate::fs::slice_from_raw_parts(name, name_len) };
    let Ok(name_str) = std::str::from_utf8(name_bytes) else {
        return -1;
    };
    match std::env::var(name_str) {
        Ok(value) => copy_to_buf(value.as_bytes(), buf, cap),
        Err(_) => -1,
    }
}

/// Buffer-ABI variant of [`glyim_env_current_dir`].
///
/// # Safety
///
/// `buf` must be valid for writes of `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_current_dir_buf(buf: *mut u8, cap: usize) -> isize {
    match std::env::current_dir() {
        Ok(path) => copy_to_buf(path.to_string_lossy().as_bytes(), buf, cap),
        Err(_) => -1,
    }
}

/// Buffer-ABI variant of [`glyim_env_current_exe`].
///
/// # Safety
///
/// `buf` must be valid for writes of `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_current_exe_buf(buf: *mut u8, cap: usize) -> isize {
    match std::env::current_exe() {
        Ok(path) => copy_to_buf(path.to_string_lossy().as_bytes(), buf, cap),
        Err(_) => -1,
    }
}

/// Buffer-ABI variant of [`glyim_env_home_dir`].
///
/// # Safety
///
/// `buf` must be valid for writes of `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_home_dir_buf(buf: *mut u8, cap: usize) -> isize {
    match dirs_home_dir() {
        Some(path_str) => copy_to_buf(path_str.as_bytes(), buf, cap),
        None => -1,
    }
}

/// Buffer-ABI variant of [`glyim_env_temp_dir`]: `std::env::temp_dir`
/// never fails, so this always succeeds given a large-enough buffer.
///
/// # Safety
///
/// `buf` must be valid for writes of `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_temp_dir_buf(buf: *mut u8, cap: usize) -> isize {
    copy_to_buf(std::env::temp_dir().to_string_lossy().as_bytes(), buf, cap)
}

/// Buffer-ABI variant of [`glyim_env_args_get`]: copies arg `index` into
/// the caller's buffer, returning its byte length or `-1` out of bounds.
///
/// # Safety
///
/// `buf` must be valid for writes of `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_args_get_buf(index: usize, buf: *mut u8, cap: usize) -> isize {
    match std::env::args().nth(index) {
        Some(arg) => copy_to_buf(arg.as_bytes(), buf, cap),
        None => -1,
    }
}

/// Set an environment variable.
///
/// # Returns
/// - `0` on success
/// - `-1` on failure (invalid UTF-8 in name or value)
///
/// # Safety
///
/// - `name` must point to valid UTF-8 data of exactly `name_len` bytes
/// - `value` must point to valid UTF-8 data of exactly `value_len` bytes
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_set_var(
    name: *const u8,
    name_len: usize,
    value: *const u8,
    value_len: usize,
) -> i32 {
    if name.is_null() || value.is_null() {
        return -1;
    }
    // SAFETY: Caller guarantees valid UTF-8 data of the given lengths.
    let name_bytes = unsafe { crate::fs::slice_from_raw_parts(name, name_len) };
    let value_bytes = unsafe { crate::fs::slice_from_raw_parts(value, value_len) };
    let name_str = match std::str::from_utf8(name_bytes) {
        Ok(s) => s,
        Err(_) => return -1,
    };
    let value_str = match std::str::from_utf8(value_bytes) {
        Ok(s) => s,
        Err(_) => return -1,
    };
    // SAFETY: We are in an extern "C" function; the caller provides the
    // variable name and value as byte slices. In Rust 2024, set_var is
    // unsafe because modifying environment variables during the lifetime
    // of the process can cause undefined behavior in some scenarios
    // (e.g. if another thread is iterating env). This is acceptable for
    // a runtime FFI function where the caller explicitly requests mutation.
    unsafe {
        std::env::set_var(name_str, value_str);
    }
    0
}

/// Remove an environment variable.
///
/// # Returns
/// - `0` on success
/// - `-1` on failure (invalid UTF-8 in name)
///
/// # Safety
///
/// - `name` must point to valid UTF-8 data of exactly `name_len` bytes
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_remove_var(name: *const u8, name_len: usize) -> i32 {
    if name.is_null() {
        return -1;
    }
    // SAFETY: Caller guarantees valid UTF-8 data of the given length.
    let name_bytes = unsafe { crate::fs::slice_from_raw_parts(name, name_len) };
    let name_str = match std::str::from_utf8(name_bytes) {
        Ok(s) => s,
        Err(_) => return -1,
    };
    // SAFETY: Same rationale as set_var — the caller explicitly requests
    // environment mutation via FFI.
    unsafe {
        std::env::remove_var(name_str);
    }
    0
}

/// Return the number of command-line arguments (including the program name).
#[unsafe(no_mangle)]
pub extern "C" fn glyim_env_args_count() -> usize {
    std::env::args().len()
}

/// Get a command-line argument by index.
///
/// On success, writes a pointer to a newly allocated buffer containing the
/// argument's UTF-8 encoding into `*out_ptr` and its byte length into
/// `*out_len`. The buffer must be freed with `glyim_free_cstr`.
///
/// # Returns
/// - `0` on success
/// - `-2` if `index` is out of bounds
///
/// # Safety
///
/// - `out_ptr` and `out_len` must be valid, non-null pointers
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_args_get(
    index: usize,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    if out_ptr.is_null() || out_len.is_null() {
        return -2;
    }
    match std::env::args().nth(index) {
        Some(arg) => {
            let ptr = alloc_ffi_bytes(arg.as_bytes());
            if ptr.is_null() {
                return -2;
            }
            // SAFETY: out_ptr and out_len are guaranteed non-null.
            unsafe {
                out_ptr.write(ptr);
                out_len.write(arg.len());
            }
            0
        }
        None => -2,
    }
}

/// Get the current working directory.
///
/// On success, writes a pointer to a newly allocated buffer into `*out_ptr`
/// and its byte length into `*out_len`. The buffer must be freed with
/// `glyim_free_cstr`.
///
/// # Returns
/// - `0` on success
/// - `-1` on failure (e.g. directory removed out from under the process)
///
/// # Safety
///
/// - `out_ptr` and `out_len` must be valid, non-null pointers
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_current_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32 {
    if out_ptr.is_null() || out_len.is_null() {
        return -1;
    }
    match std::env::current_dir() {
        Ok(path) => {
            let path_str = path.to_string_lossy().into_owned();
            let ptr = alloc_ffi_bytes(path_str.as_bytes());
            if ptr.is_null() {
                return -1;
            }
            // SAFETY: out_ptr and out_len are guaranteed non-null.
            unsafe {
                out_ptr.write(ptr);
                out_len.write(path_str.len());
            }
            0
        }
        Err(_) => -1,
    }
}

/// Get the path to the current executable.
///
/// On success, writes a pointer to a newly allocated buffer into `*out_ptr`
/// and its byte length into `*out_len`. The buffer must be freed with
/// `glyim_free_cstr`.
///
/// # Returns
/// - `0` on success
/// - `-1` on failure
///
/// # Safety
///
/// - `out_ptr` and `out_len` must be valid, non-null pointers
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_current_exe(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32 {
    if out_ptr.is_null() || out_len.is_null() {
        return -1;
    }
    match std::env::current_exe() {
        Ok(path) => {
            let path_str = path.to_string_lossy().into_owned();
            let ptr = alloc_ffi_bytes(path_str.as_bytes());
            if ptr.is_null() {
                return -1;
            }
            // SAFETY: out_ptr and out_len are guaranteed non-null.
            unsafe {
                out_ptr.write(ptr);
                out_len.write(path_str.len());
            }
            0
        }
        Err(_) => -1,
    }
}

/// Get the home directory.
///
/// On success, writes a pointer to a newly allocated buffer into `*out_ptr`
/// and its byte length into `*out_len`. The buffer must be freed with
/// `glyim_free_cstr`.
///
/// # Returns
/// - `0` on success
/// - `-1` if the home directory cannot be determined (e.g. `$HOME` not set)
///
/// # Safety
///
/// - `out_ptr` and `out_len` must be valid, non-null pointers
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_home_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32 {
    if out_ptr.is_null() || out_len.is_null() {
        return -1;
    }
    match dirs_home_dir() {
        Some(path_str) => {
            let ptr = alloc_ffi_bytes(path_str.as_bytes());
            if ptr.is_null() {
                return -1;
            }
            // SAFETY: out_ptr and out_len are guaranteed non-null.
            unsafe {
                out_ptr.write(ptr);
                out_len.write(path_str.len());
            }
            0
        }
        None => -1,
    }
}

/// Get the temporary directory path.
///
/// On success, writes a pointer to a newly allocated buffer into `*out_ptr`
/// and its byte length into `*out_len`. The buffer must be freed with
/// `glyim_free_cstr`.
///
/// # Returns
/// - `0` on success (always succeeds; falls back to `/tmp` on Unix)
/// - `-1` only if allocation fails
///
/// # Safety
///
/// - `out_ptr` and `out_len` must be valid, non-null pointers
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_temp_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32 {
    if out_ptr.is_null() || out_len.is_null() {
        return -1;
    }
    let path = std::env::temp_dir();
    let path_str = path.to_string_lossy().into_owned();
    let ptr = alloc_ffi_bytes(path_str.as_bytes());
    if ptr.is_null() {
        return -1;
    }
    // SAFETY: out_ptr and out_len are guaranteed non-null.
    unsafe {
        out_ptr.write(ptr);
        out_len.write(path_str.len());
    }
    0
}

/// Return the number of environment variables.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_env_vars_count() -> usize {
    std::env::vars().count()
}

/// Get an environment variable by index.
///
/// On success, writes the key and value into the provided buffers.
/// Returns 0 on success, -1 if the index is out of bounds, or -2 if the buffers are too small.
///
/// # Safety
///
/// - `key_buf` and `val_buf` must be valid, writable buffers of the given capacities.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_env_vars_get(
    index: usize,
    key_buf: *mut u8,
    key_cap: usize,
    val_buf: *mut u8,
    val_cap: usize,
) -> i32 {
    // Collect all env vars into a vector (to allow indexing by position).
    let vars: Vec<(String, String)> = std::env::vars().collect();
    if index >= vars.len() {
        return -1;
    }
    let (key, value) = &vars[index];
    let key_bytes = key.as_bytes();
    let val_bytes = value.as_bytes();
    // Check if buffers are large enough (including null terminator? We'll copy without null terminator).
    if key_bytes.len() >= key_cap || val_bytes.len() >= val_cap {
        return -2; // buffers too small
    }
    // SAFETY: Caller guarantees valid writable buffers.
    unsafe {
        std::ptr::copy_nonoverlapping(key_bytes.as_ptr(), key_buf, key_bytes.len());
        std::ptr::copy_nonoverlapping(val_bytes.as_ptr(), val_buf, val_bytes.len());
    }
    0
}

/// Determine the user's home directory.
///
/// Checks `HOME` environment variable first (Unix convention).
fn dirs_home_dir() -> Option<String> {
    if let Some(home) = std::env::var_os("HOME") {
        let home_str = home.to_string_lossy().into_owned();
        if !home_str.is_empty() {
            return Some(home_str);
        }
    }
    // Windows fallback: USERPROFILE
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let profile_str = profile.to_string_lossy().into_owned();
        if !profile_str.is_empty() {
            return Some(profile_str);
        }
    }
    // Windows fallback: HOMEDRIVE + HOMEPATH
    if let (Some(drive), Some(path)) = (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH"))
    {
        let drive_str = drive.to_string_lossy();
        let path_str = path.to_string_lossy();
        if !drive_str.is_empty() && !path_str.is_empty() {
            let home = format!("{drive_str}{path_str}");
            if !home.is_empty() {
                return Some(home);
            }
        }
    }
    None
}
// ---------------------------------------------------------------------------
// Process functions
// ---------------------------------------------------------------------------

/// Global registry of spawned child processes, keyed by handle.
///
/// Each spawned child is assigned a monotonically increasing handle.
/// The handle is returned to the FFI caller and used to refer to the
/// child in subsequent `wait`, `wait_output`, and `kill` calls.
struct ProcessRegistry {
    children: FxHashMap<usize, Child>,
    next_handle: usize,
}

impl ProcessRegistry {
    fn new() -> Self {
        Self {
            children: FxHashMap::default(),
            next_handle: 1,
        }
    }
}

fn process_registry() -> &'static Mutex<ProcessRegistry> {
    static REGISTRY: OnceLock<Mutex<ProcessRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(ProcessRegistry::new()))
}

/// Split a byte slice on null bytes, producing owned strings for each segment.
///
/// Empty segments (consecutive nulls or trailing null) are skipped.
fn split_null_separated(data: &[u8]) -> Vec<String> {
    if data.is_empty() {
        return Vec::new();
    }
    data.split(|&b| b == 0)
        .filter(|seg| !seg.is_empty())
        .map(|seg| String::from_utf8_lossy(seg).into_owned())
        .collect()
}

/// Spawn a child process.
///
/// `cmd` is the program name to execute (searched on `PATH`). `args` is a
/// null-separated byte sequence of arguments; the first element is
/// conventionally the program name (argv[0]). If `args` is null or `args_len`
/// is zero, the program is launched with no arguments.
///
/// On success, writes a non-zero handle into `*out_handle`.
///
/// # Returns
/// - `0` on success
/// - `-1` on failure (program not found, invalid arguments, etc.)
///
/// # Safety
///
/// - `cmd` must point to valid UTF-8 data of exactly `cmd_len` bytes
/// - If `args` is non-null, it must point to `args_len` bytes of
///   null-separated UTF-8 data
/// - `out_handle` must be a valid, non-null pointer
#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_process_spawn(
    cmd: *const u8,
    cmd_len: usize,
    args: *const u8,
    args_len: usize,
    out_handle: *mut usize,
) -> i32 {
    if cmd.is_null() || out_handle.is_null() {
        return -1;
    }
    // SAFETY: Caller guarantees cmd points to valid UTF-8 data of cmd_len bytes.
    let cmd_bytes = unsafe { crate::fs::slice_from_raw_parts(cmd, cmd_len) };
    let cmd_str = match std::str::from_utf8(cmd_bytes) {
        Ok(s) => s,
        Err(_) => return -1,
    };

    let arg_strings = if args.is_null() || args_len == 0 {
        Vec::new()
    } else {
        // SAFETY: Caller guarantees args points to args_len bytes.
        let args_bytes = unsafe { crate::fs::slice_from_raw_parts(args, args_len) };
        split_null_separated(args_bytes)
    };

    let mut command = Command::new(cmd_str);
    if !arg_strings.is_empty() {
        command.args(&arg_strings);
    }
    #[cfg(windows)]
    {
        // Spawn the child in its own process group so that a later
        // `GenerateConsoleCtrlEvent` (SIGTERM-equivalent graceful signal) can
        // reach it. Without this flag the console-control event only goes to the
        // caller's own group and graceful signaling silently fails.
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());

    match command.spawn() {
        Ok(child) => {
            let mut registry = process_registry()
                .lock()
                .expect("process registry lock poisoned");
            let handle = registry.next_handle;
            registry.next_handle = registry.next_handle.saturating_add(1);
            registry.children.insert(handle, child);
            // SAFETY: out_handle is guaranteed non-null.
            unsafe {
                out_handle.write(handle);
            }
            0
        }
        Err(_) => -1,
    }
}

/// Wait for a child process to exit.
///
/// Writes the process exit code into `*out_exit_code`.
/// The child handle is consumed and no longer valid after this call.
///
/// # Returns
/// - `0` on success
/// - `-1` if the handle is invalid or the child has already been reaped
///
/// # Safety
///
/// - `handle` must be a valid handle previously returned by `glyim_process_spawn`
/// - `out_exit_code` must be a valid, non-null pointer
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_process_wait(handle: usize, out_exit_code: *mut i32) -> i32 {
    if out_exit_code.is_null() {
        return -1;
    }
    let mut registry = process_registry()
        .lock()
        .expect("process registry lock poisoned");
    let removed_child = registry.children.remove(&handle);
    // T120-PATCHED [RT-35]: release the registry lock before the blocking
    // `child.wait()` below. The registry lock is process-global; holding it
    // across the wait made concurrent `spawn`/`kill`/`wait` calls block
    // until the waited child exits, which deadlocks the documented
    // kill-during-wait scenario.
    drop(registry);
    if let Some(mut child) = removed_child {
        // T121-PATCHED [RT-37]: `glyim_process_spawn` always sets
        // `Stdio::piped()` for stdout/stderr, but a plain `wait` never
        // reads them. A child writing more than the pipe buffer (~64 KiB)
        // blocks forever on write, and the parent blocks in `wait()` ->
        // classic deadlock. Drain both pipes on background threads while
        // waiting, then discard the bytes.
        let stdout_handle = child.stdout.take().map(|mut s| {
            std::thread::spawn(move || {
                let mut sink = std::io::sink();
                let _ = std::io::copy(&mut s, &mut sink);
            })
        });
        let stderr_handle = child.stderr.take().map(|mut s| {
            std::thread::spawn(move || {
                let mut sink = std::io::sink();
                let _ = std::io::copy(&mut s, &mut sink);
            })
        });
        let result = match child.wait() {
            Ok(status) => {
                let code = status.code().unwrap_or(-1);
                // SAFETY: out_exit_code is guaranteed non-null.
                unsafe {
                    out_exit_code.write(code);
                }
                0
            }
            Err(_) => -1,
        };
        if let Some(h) = stdout_handle {
            let _ = h.join();
        }
        if let Some(h) = stderr_handle {
            let _ = h.join();
        }
        result
    } else {
        -1
    }
}

/// Wait for a child process to exit and capture its output.
///
/// Writes pointers to newly allocated buffers containing the child's stdout
/// and stderr into `*stdout_ptr`/`*stderr_ptr` and their lengths into
/// `*stdout_len`/`*stderr_len`. The buffers must be freed with `glyim_free_cstr`.
/// Writes the exit code into `*out_exit_code`.
/// The child handle is consumed and no longer valid after this call.
///
/// If the child produced no output on a stream, the corresponding pointer
/// will be null and length zero.
///
/// # Returns
/// - `0` on success
/// - `-1` if the handle is invalid or the child has already been reaped
///
/// # Safety
///
/// - `handle` must be a valid handle previously returned by `glyim_process_spawn`
/// - All output pointers and length pointers must be valid and non-null
/// - `out_exit_code` must be a valid, non-null pointer
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_process_wait_output(
    handle: usize,
    stdout_ptr: *mut *mut u8,
    stdout_len: *mut usize,
    stderr_ptr: *mut *mut u8,
    stderr_len: *mut usize,
    out_exit_code: *mut i32,
) -> i32 {
    if stdout_ptr.is_null()
        || stdout_len.is_null()
        || stderr_ptr.is_null()
        || stderr_len.is_null()
        || out_exit_code.is_null()
    {
        return -1;
    }
    let mut registry = process_registry()
        .lock()
        .expect("process registry lock poisoned");
    if let Some(child) = registry.children.remove(&handle) {
        match child.wait_with_output() {
            Ok(output) => {
                let stdout_data = output.stdout.as_slice();
                let stderr_data = output.stderr.as_slice();

                let s_ptr = alloc_ffi_bytes(stdout_data);
                let e_ptr = alloc_ffi_bytes(stderr_data);

                let code = output.status.code().unwrap_or(-1);
                // SAFETY: All output pointers are guaranteed non-null.
                unsafe {
                    stdout_ptr.write(s_ptr);
                    stdout_len.write(stdout_data.len());
                    stderr_ptr.write(e_ptr);
                    stderr_len.write(stderr_data.len());
                    out_exit_code.write(code);
                }
                0
            }
            Err(_) => -1,
        }
    } else {
        -1
    }
}

/// Send a termination signal to a child process.
///
/// On Unix, `signal` is passed through to `kill(pid, signal)` so callers can
/// request e.g. `SIGTERM` (15) for graceful shutdown vs `SIGKILL` (9) for an
/// abrupt termination. An out-of-range signal falls back to `SIGKILL`.
///
/// On Windows (plan §17.3), POSIX signals do not exist, so the `signal`
/// parameter must be *mapped* rather than ignored. The intended semantics are:
///
/// | `signal`             | Windows behavior                                              |
/// |----------------------|--------------------------------------------------------------|
/// | `SIGTERM` (15)       | `GenerateConsoleCtrlEvent(CTRL_C_EVENT, pid)` — graceful,    |
/// |                      |   cooperating console apps observe the event and exit cleanly|
/// | `SIGKILL` (9) / other| `TerminateProcess(handle, 1)` — hard, immediate termination |
/// | out-of-range         | falls back to hard `TerminateProcess`                       |
///
/// `GenerateConsoleCtrlEvent` is the graceful counterpart to `SIGTERM`. The
/// Windows branch now branches on `signal`: `SIGTERM` (15) / `SIGINT` (2) send a
/// `GenerateConsoleCtrlEvent` (`CTRL_BREAK_EVENT` / `CTRL_C_EVENT`) to the child's
/// process group (the child is spawned with `CREATE_NEW_PROCESS_GROUP` on
/// Windows so it can receive the event), while `SIGKILL` (9) / out-of-range
/// values perform a hard `TerminateProcess`. A graceful event that fails to
/// deliver falls back to a hard kill.
///
/// The handle remains valid after `kill`; use `wait` or `wait_output` to
/// reap the child afterward.
///
/// # Returns
/// - `0` on success
/// - `-1` if the handle is invalid or the child has already been reaped
///
/// # Safety
///
/// - `handle` must be a valid handle previously returned by `glyim_process_spawn`
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_process_kill(handle: usize, signal: i32) -> i32 {
    let mut registry = process_registry()
        .lock()
        .expect("process registry lock poisoned");
    #[cfg(unix)]
    {
        if let Some(child) = registry.children.get_mut(&handle) {
            let pid = child.id() as libc::pid_t;
            // Map the requested signal; invalid values fall back to SIGKILL.
            let sig = if signal > 0 && signal <= libc::SIGKILL {
                signal as libc::c_int
            } else {
                libc::SIGKILL
            };
            // SAFETY: pid is a live child process; signal values are validated.
            let ret = unsafe { libc::kill(pid, sig) };
            if ret == 0 { 0 } else { -1 }
        } else {
            -1
        }
    }
    #[cfg(not(unix))]
    {
        // Windows: no POSIX signals, so map the requested signal to a Windows
        // console-control event for graceful shutdown, falling back to a hard
        // `TerminateProcess` for `SIGKILL`/out-of-range values (see the doc
        // comment on the function for the full signal mapping table).
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Console::{
            CTRL_BREAK_EVENT, CTRL_C_EVENT, GenerateConsoleCtrlEvent,
        };
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, TerminateProcess,
        };

        if let Some(ref mut child) = registry.children.get_mut(&handle) {
            // Map SIGTERM (15) / SIGINT (2) to a graceful console event;
            // everything else (incl. SIGKILL 9 and out-of-range) hard-kills.
            let graceful = matches!(signal, 2 | 15);
            if graceful {
                let ctrl_event = if signal == 2 {
                    CTRL_C_EVENT
                } else {
                    CTRL_BREAK_EVENT
                };
                // pid must be the actual child process id; the registry stores a
                // synthetic handle, so read the child's real pid.
                let pid = child.id();
                // 0 as the second arg targets the whole process group, which is
                // why spawn sets CREATE_NEW_PROCESS_GROUP on Windows.
                let ok = unsafe { GenerateConsoleCtrlEvent(ctrl_event, pid) };
                if ok != 0 {
                    return 0;
                }
                // If the graceful event didn't deliver (e.g. the child isn't in
                // a console), fall through to a hard kill below.
            }
            // Hard terminate path (SIGKILL, out-of-range, or graceful fallback).
            let pid = child.id();
            let raw = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
            if raw.is_null() {
                return -1;
            }
            let ok = unsafe { TerminateProcess(raw, 1) };
            unsafe {
                CloseHandle(raw);
            }
            if ok != 0 { 0 } else { -1 }
        } else {
            -1
        }
    }
}

/// Terminate the current process with the given exit code.
///
/// This function never returns.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_process_exit(code: i32) -> ! {
    std::process::exit(code)
}

/// Abort the current process immediately.
///
/// This function never returns. Terminates the process with exit code
/// `101`, matching the interpreter's `InterpError::Panic` mapping
/// (`interpreter_runner.rs`: a `Panic` from a `-> !` abort hook becomes
/// `exit_code: 101`). Using `std::process::abort()` here — as this did
/// before — raised `SIGABRT`, which `ExitStatus::code()` reports as
/// `None`, so the LLVM and interpreter sides disagreed on the observable
/// exit status for `core/abort_stops.g` (interp=101, llvm=None). This
/// keeps the fixture's `// exit-code: 101` contract satisfied on both
/// backends.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_process_abort() -> ! {
    // §3.5.29: match the interpreter side, which returns
    // `InterpError::Panic("program aborted")` (rendered as
    // "thread 'main' panicked: program aborted\n" by `interpreter_runner`).
    // Before this, the LLVM path exited 101 with no stderr at all, so the
    // two backends disagreed on observable output for the same `.g` program.
    // `abort_stops.g` (run-pass, exit-code: 101) does not gate on stderr, so
    // adding a message here does not change its outcome.
    use std::io::Write as _;
    let stderr = std::io::stderr();
    let mut lock = stderr.lock();
    let _ = lock.write_all(b"thread 'main' panicked: program aborted\n");
    let _ = lock.flush();
    std::process::exit(101)
}

/// Abort the process with a panic-style message on stderr.
///
/// Same exit code as [`glyim_process_abort`] (101), but writes
/// `thread 'main' panicked: <msg>` + newline to stderr first. Used by the
/// LLVM backend for abort sites where a diagnostic is available (integer
/// division/remainder by zero, unwrap miss, unreachable). Kept separate
/// from the zero-arg [`glyim_process_abort`] so existing `.g` callers
/// (`process.abort`, `alloc`'s OOM handler, `core/abort_stops.g`) keep
/// their silent-abort contract.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_process_abort_with_msg(msg: *const u8, len: usize) -> ! {
    glyim_panic(msg, len)
}

/// Get the process ID of the calling process.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_process_getpid() -> u32 {
    std::process::id()
}

/// Get the process ID of the parent of the calling process.
///
/// Returns 0 if the parent PID cannot be determined.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_process_getppid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getppid is a POSIX function that always succeeds and returns
        // the caller's parent PID with no side effects.
        unsafe { libc::getppid() as u32 }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;

        // SAFETY: standard Toolhelp32 snapshot usage; the handle is checked
        // against INVALID_HANDLE_VALUE and always closed before returning.
        unsafe {
            let current_pid = GetCurrentProcessId();
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return 0;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut found = 0u32;
            if Process32FirstW(snapshot, &mut entry) != 0 {
                loop {
                    if entry.th32ProcessID == current_pid {
                        found = entry.th32ParentProcessID;
                        break;
                    }
                    if Process32NextW(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snapshot);
            found
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        // Genuinely no known primitive on this target family (e.g. wasm); an
        // honest 0 rather than a fabricated value.
        0
    }
}

// ---------------------------------------------------------------------------
// Networking (TCP & UDP)
// ---------------------------------------------------------------------------

static NEXT_SOCKET_ID: AtomicU32 = AtomicU32::new(1);

fn alloc_socket_id() -> SocketId {
    NEXT_SOCKET_ID.fetch_add(1, Ordering::Relaxed)
}

type SocketId = u32;

struct TcpStreamStore {
    streams: FxHashMap<SocketId, TcpStream>,
}
struct TcpListenerStore {
    listeners: FxHashMap<SocketId, TcpListener>,
}
struct UdpSocketStore {
    sockets: FxHashMap<SocketId, UdpSocket>,
}

fn tcp_streams() -> &'static Mutex<TcpStreamStore> {
    static STREAMS: OnceLock<Mutex<TcpStreamStore>> = OnceLock::new();
    STREAMS.get_or_init(|| {
        Mutex::new(TcpStreamStore {
            streams: FxHashMap::default(),
        })
    })
}
fn tcp_listeners() -> &'static Mutex<TcpListenerStore> {
    static LISTENERS: OnceLock<Mutex<TcpListenerStore>> = OnceLock::new();
    LISTENERS.get_or_init(|| {
        Mutex::new(TcpListenerStore {
            listeners: FxHashMap::default(),
        })
    })
}
fn udp_sockets() -> &'static Mutex<UdpSocketStore> {
    static SOCKETS: OnceLock<Mutex<UdpSocketStore>> = OnceLock::new();
    SOCKETS.get_or_init(|| {
        Mutex::new(UdpSocketStore {
            sockets: FxHashMap::default(),
        })
    })
}

/// Helper: convert raw bytes to string (assumes valid UTF-8, null-terminated or length provided)
unsafe fn bytes_to_string(ptr: *const u8, len: usize) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let slice = unsafe { crate::fs::slice_from_raw_parts(ptr, len) };
    std::str::from_utf8(slice)
        .ok()
        .map(std::string::ToString::to_string)
}

// TCP functions
#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_tcp_connect(addr: *const u8, addr_len: usize, port: u16) -> i32 {
    let addr_str = match unsafe { bytes_to_string(addr, addr_len) } {
        Some(s) => s,
        None => return -1,
    };
    let full_addr = format!("{addr_str}:{port}");
    let stream = match TcpStream::connect(&full_addr) {
        Ok(s) => s,
        Err(_) => return -1,
    };
    let id = alloc_socket_id();
    lock_recover(tcp_streams()).streams.insert(id, stream);
    id as i32
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_tcp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32 {
    let addr_str = match unsafe { bytes_to_string(addr, addr_len) } {
        Some(s) => s,
        None => return -1,
    };
    let full_addr = format!("{addr_str}:{port}");
    // Bind using standard TcpListener, then set SO_REUSEADDR via socket2 SockRef
    let listener = match std::net::TcpListener::bind(&full_addr) {
        Ok(l) => l,
        Err(_) => return -1,
    };
    // Set SO_REUSEADDR using socket2
    use socket2::SockRef;
    if SockRef::from(&listener).set_reuse_address(true).is_err() {
        return -1;
    }
    let id = alloc_socket_id();
    lock_recover(tcp_listeners()).listeners.insert(id, listener);
    id as i32
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_tcp_accept(fd: i32) -> i32 {
    let fd = fd as u32;
    let mut listener_store = lock_recover(tcp_listeners());
    let listener = match listener_store.listeners.get_mut(&fd) {
        Some(l) => l,
        None => return -1,
    };
    let (stream, _) = match listener.accept() {
        Ok(pair) => pair,
        Err(_) => return -1,
    };
    drop(listener_store);
    let new_id = alloc_socket_id();
    lock_recover(tcp_streams()).streams.insert(new_id, stream);
    new_id as i32
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_tcp_read(fd: i32, buf: *mut u8, count: usize) -> isize {
    if buf.is_null() {
        return -1;
    }
    let fd = fd as u32;
    let mut store = lock_recover(tcp_streams());
    let stream = match store.streams.get_mut(&fd) {
        Some(s) => s,
        None => return -1,
    };
    let slice = unsafe { crate::fs::slice_from_raw_parts_mut(buf, count) };
    match stream.read(slice) {
        Ok(n) => n as isize,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_tcp_write(fd: i32, buf: *const u8, count: usize) -> isize {
    if buf.is_null() {
        return -1;
    }
    let fd = fd as u32;
    let mut store = lock_recover(tcp_streams());
    let stream = match store.streams.get_mut(&fd) {
        Some(s) => s,
        None => return -1,
    };
    let slice = unsafe { crate::fs::slice_from_raw_parts(buf, count) };
    match stream.write_all(slice) {
        Ok(()) => count as isize,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_tcp_local_addr(fd: i32, buf: *mut u8, buf_len: usize) -> i32 {
    let fd = fd as u32;
    let addr = {
        let streams = lock_recover(tcp_streams());
        if let Some(stream) = streams.streams.get(&fd) {
            stream.local_addr()
        } else {
            drop(streams);
            let listeners = lock_recover(tcp_listeners());
            match listeners.listeners.get(&fd) {
                Some(listener) => listener.local_addr(),
                None => return -1,
            }
        }
    };
    let addr = match addr {
        Ok(a) => a,
        Err(_) => return -1,
    };
    let addr_str = addr.to_string();
    let bytes = addr_str.as_bytes();
    if bytes.len() >= buf_len {
        return -1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
        *buf.add(bytes.len()) = 0;
    }
    bytes.len() as i32
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_tcp_peer_addr(fd: i32, buf: *mut u8, buf_len: usize) -> i32 {
    let fd = fd as u32;
    let store = lock_recover(tcp_streams());
    let stream = match store.streams.get(&fd) {
        Some(s) => s,
        None => return -1,
    };
    let addr = match stream.peer_addr() {
        Ok(a) => a,
        Err(_) => return -1,
    };
    let addr_str = addr.to_string();
    let bytes = addr_str.as_bytes();
    if bytes.len() >= buf_len {
        return -1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
        *buf.add(bytes.len()) = 0;
    }
    bytes.len() as i32
}

/// Set non-blocking mode on a TCP stream.
///
/// # Returns
/// - `0` on success
/// - `-1` on failure (invalid fd or socket error)
///
/// # Safety
///
/// - `fd` must be a valid TCP stream descriptor
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_net_tcp_set_nonblocking(fd: i32, nonblocking: i32) -> i32 {
    use socket2::SockRef;
    let fd = fd as u32;
    let store = lock_recover(tcp_streams());
    let stream = match store.streams.get(&fd) {
        Some(s) => s,
        None => return -1,
    };
    // Use socket2 to set non-blocking.
    match SockRef::from(stream).set_nonblocking(nonblocking != 0) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

// UDP functions
#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_udp_bind(addr: *const u8, addr_len: usize, port: u16) -> i32 {
    let addr_str = match unsafe { bytes_to_string(addr, addr_len) } {
        Some(s) => s,
        None => return -1,
    };
    let full_addr = format!("{addr_str}:{port}");
    let socket = match UdpSocket::bind(&full_addr) {
        Ok(s) => s,
        Err(_) => return -1,
    };
    let id = alloc_socket_id();
    lock_recover(udp_sockets()).sockets.insert(id, socket);
    id as i32
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_udp_send_to(
    fd: i32,
    buf: *const u8,
    count: usize,
    dest_addr: *const u8,
    dest_addr_len: usize,
    dest_port: u16,
) -> isize {
    if buf.is_null() {
        return -1;
    }
    let fd = fd as u32;
    let addr_str = match unsafe { bytes_to_string(dest_addr, dest_addr_len) } {
        Some(s) => s,
        None => return -1,
    };
    let target = match format!("{addr_str}:{dest_port}").to_socket_addrs() {
        Ok(mut addrs) => addrs.next(),
        Err(_) => None,
    };
    let target = match target {
        Some(addr) => addr,
        None => return -1,
    };
    let mut store = lock_recover(udp_sockets());
    let socket = match store.sockets.get_mut(&fd) {
        Some(s) => s,
        None => return -1,
    };
    let slice = unsafe { crate::fs::slice_from_raw_parts(buf, count) };
    match socket.send_to(slice, target) {
        Ok(n) => n as isize,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_udp_recv_from(
    fd: i32,
    buf: *mut u8,
    count: usize,
    src_addr: *mut u8,
    src_addr_len: *mut usize,
    src_port: *mut u16,
) -> isize {
    if buf.is_null() || src_addr.is_null() || src_addr_len.is_null() || src_port.is_null() {
        return -1;
    }
    let fd = fd as u32;
    let mut store = lock_recover(udp_sockets());
    let socket = match store.sockets.get_mut(&fd) {
        Some(s) => s,
        None => return -1,
    };
    let slice = unsafe { crate::fs::slice_from_raw_parts_mut(buf, count) };
    let (n, addr) = match socket.recv_from(slice) {
        Ok((n, addr)) => (n, addr),
        Err(_) => return -1,
    };

    // Use proper SocketAddr parsing to get IP and port.
    let ip_str = addr.ip().to_string(); // This handles both IPv4 and IPv6 correctly.
    let port = addr.port();

    let ip_bytes = ip_str.as_bytes();
    let max_len = unsafe { *src_addr_len };
    if ip_bytes.len() >= max_len {
        return -1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(ip_bytes.as_ptr(), src_addr, ip_bytes.len());
        // Add null terminator (optional, but consistent with previous behavior)
        *src_addr.add(ip_bytes.len()) = 0;
        *src_addr_len = ip_bytes.len() + 1; // including null
        *src_port = port;
    }
    n as isize
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_udp_connect(
    fd: i32,
    addr: *const u8,
    addr_len: usize,
    port: u16,
) -> i32 {
    let fd = fd as u32;
    let addr_str = match unsafe { bytes_to_string(addr, addr_len) } {
        Some(s) => s,
        None => return -1,
    };
    let target = match format!("{addr_str}:{port}").to_socket_addrs() {
        Ok(mut addrs) => addrs.next(),
        Err(_) => None,
    };
    let target = match target {
        Some(addr) => addr,
        None => return -1,
    };
    let mut store = lock_recover(udp_sockets());
    let socket = match store.sockets.get_mut(&fd) {
        Some(s) => s,
        None => return -1,
    };
    match socket.connect(target) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_udp_send(fd: i32, buf: *const u8, count: usize) -> isize {
    if buf.is_null() {
        return -1;
    }
    let fd = fd as u32;
    let mut store = lock_recover(udp_sockets());
    let socket = match store.sockets.get_mut(&fd) {
        Some(s) => s,
        None => return -1,
    };
    let slice = unsafe { crate::fs::slice_from_raw_parts(buf, count) };
    match socket.send(slice) {
        Ok(n) => n as isize,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_net_udp_recv(fd: i32, buf: *mut u8, count: usize) -> isize {
    if buf.is_null() {
        return -1;
    }
    let fd = fd as u32;
    let mut store = lock_recover(udp_sockets());
    let socket = match store.sockets.get_mut(&fd) {
        Some(s) => s,
        None => return -1,
    };
    let slice = unsafe { crate::fs::slice_from_raw_parts_mut(buf, count) };
    match socket.recv(slice) {
        Ok(n) => n as isize,
        Err(_) => -1,
    }
}

// ---------------------------------------------------------------------------
// Threading
// ---------------------------------------------------------------------------

type ThreadId = usize;

thread_local! {
    /// The current thread's id in the `ThreadStore` id space. `0` means
    /// "not yet assigned". Spawned threads set this at entry to the id
    /// `glyim_thread_spawn` returned; other threads (the process main thread,
    /// runtime helper threads) get one lazily on first `current_id()`.
    static CURRENT_ID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Monotonic thread-id allocator, independent of the store lock so an id can
/// be reserved *before* spawning (the closure needs it). Id `1` is reserved
/// for the process main thread.
static NEXT_THREAD_ID: AtomicUsize = AtomicUsize::new(2);

struct ThreadInfo {
    /// `None` for the process main thread (or any thread we did not spawn —
    /// it cannot be joined).
    handle: Option<JoinHandle<()>>,
    thread: Arc<std::thread::Thread>,
}
struct ThreadStore {
    infos: FxHashMap<ThreadId, ThreadInfo>,
}

fn threads() -> &'static Mutex<ThreadStore> {
    static THREADS: OnceLock<Mutex<ThreadStore>> = OnceLock::new();
    THREADS.get_or_init(|| {
        Mutex::new(ThreadStore {
            infos: FxHashMap::default(),
        })
    })
}

/// Allocate an id for a thread we did not spawn (the main thread) and register
/// it so `glyim_thread_unpark` can wake it. Idempotent per thread via the
/// `CURRENT_ID` thread-local.
fn ensure_current_thread_registered() -> ThreadId {
    CURRENT_ID.with(|c| {
        let existing = c.get();
        if existing != 0 {
            return existing;
        }
        let id = NEXT_THREAD_ID.fetch_add(1, Ordering::Relaxed);
        let info = ThreadInfo {
            handle: None,
            thread: Arc::new(std::thread::current()),
        };
        lock_recover(threads()).infos.insert(id, info);
        c.set(id);
        id
    })
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_spawn(f: extern "C" fn(*mut u8), arg: *mut u8) -> usize {
    let arg_usize = arg as usize;
    // Reserve the id BEFORE spawning so the closure can install it as the
    // thread's `CURRENT_ID` (RT-21): the reactor unparks by this id.
    let id = NEXT_THREAD_ID.fetch_add(1, Ordering::Relaxed);
    let handle = thread::spawn(move || {
        CURRENT_ID.with(|c| c.set(id));
        let arg_ptr = arg_usize as *mut u8;
        f(arg_ptr);
    });
    let thread = handle.thread().clone();
    let info = ThreadInfo {
        handle: Some(handle),
        thread: Arc::new(thread),
    };
    lock_recover(threads()).infos.insert(id, info);
    id
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point. `f` must be a valid function pointer; `arg` must be a
/// pointer the caller intends `f` to receive exactly once. `name`/`name_len`
/// optionally describe a thread name (NUL-terminated UTF-8 slice, may be null
/// when `name_len == 0`); `stack_size` of 0 means "use the OS default".
pub unsafe extern "C" fn glyim_thread_spawn_named(
    name: *const u8,
    name_len: usize,
    stack_size: usize,
    f: extern "C" fn(*mut u8),
    arg: *mut u8,
) -> usize {
    let arg_usize = arg as usize;
    let mut builder = thread::Builder::new();
    if !name.is_null() && name_len > 0 {
        let bytes = unsafe { crate::fs::slice_from_raw_parts(name, name_len) };
        if let Ok(s) = std::str::from_utf8(bytes) {
            builder = builder.name(s.to_string());
        }
    }
    if stack_size > 0 {
        builder = builder.stack_size(stack_size);
    }
    let id = NEXT_THREAD_ID.fetch_add(1, Ordering::Relaxed);
    let spawned = builder.spawn(move || {
        CURRENT_ID.with(|c| c.set(id));
        let arg_ptr = arg_usize as *mut u8;
        f(arg_ptr);
    });
    let handle = match spawned {
        Ok(h) => h,
        Err(_) => return 0,
    };
    let thread = handle.thread().clone();
    let info = ThreadInfo {
        handle: Some(handle),
        thread: Arc::new(thread),
    };
    lock_recover(threads()).infos.insert(id, info);
    id
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_join(handle: usize) -> i32 {
    let handle_id = handle;
    let mut store = lock_recover(threads());
    if let Some(info) = store.infos.remove(&handle_id) {
        drop(store);
        match info.handle {
            Some(h) => match h.join() {
                Ok(()) => 0,
                Err(_) => -1,
            },
            // The main thread (or an unjoined runtime thread) has no handle.
            None => -1,
        }
    } else {
        -1
    }
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_yield() {
    thread::yield_now();
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_sleep(secs: u64, nanos: u32) {
    let duration = Duration::new(secs, nanos);
    thread::sleep(duration);
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_park() {
    thread::park();
}

/// Park the current thread with a timeout.
///
/// Blocks the current thread until either the token is made available or
/// the specified duration has elapsed.
///
/// # Safety
///
/// This is a safe FFI function.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_thread_park_timeout(secs: u64, nanos: u32) {
    let duration = std::time::Duration::new(secs, nanos);
    std::thread::park_timeout(duration);
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_unpark(handle: usize) {
    let handle_id = handle;
    let store = lock_recover(threads());
    if let Some(info) = store.infos.get(&handle_id) {
        info.thread.unpark();
    }
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_current_id() -> usize {
    // Return the thread's `ThreadStore` id — the SAME id space
    // `glyim_thread_unpark` looks up (RT-21). The previous implementation
    // returned `pthread_self()`, an address that is never a store key, so
    // `reactor`-driven wake-ups (`net.g`'s Read/WriteFuture) silently failed
    // and all async socket I/O hung. Spawned threads install their id at
    // entry; the main thread gets one lazily here.
    CURRENT_ID.with(|c| {
        if c.get() == 0 {
            ensure_current_thread_registered();
        }
        c.get()
    })
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_thread_available_parallelism() -> usize {
    match thread::available_parallelism() {
        Ok(n) => n.get(),
        Err(_) => 1,
    }
}

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

static START: OnceLock<Instant> = OnceLock::new();

fn monotonic_base() -> &'static Instant {
    START.get_or_init(Instant::now)
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_time_now_secs() -> u64 {
    monotonic_base().elapsed().as_secs()
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_time_now_nanos() -> u64 {
    // T122-PATCHED [RT-36]: use the full duration, not just the sub-second
    // component. The previous body sawtoothed 0..10^9 each second, so
    // `t2 - t1` across a second boundary came out negative — any timeout
    // or elapsed-time math in .g code was wrong.
    monotonic_base().elapsed().as_nanos() as u64
}

/// Monotonic nanoseconds since process start (combines secs + nanos into a
/// single 64-bit value). Used by `std::time::Instant::now`.
#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_time_now() -> u64 {
    let elapsed = monotonic_base().elapsed();
    elapsed.as_secs() * 1_000_000_000 + u64::from(elapsed.subsec_nanos())
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_time_system_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
/// # Safety
/// FFI entry point.
pub unsafe extern "C" fn glyim_time_system_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::from(d.subsec_nanos()))
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Modules
// ---------------------------------------------------------------------------

pub mod fs;
/// Raw file-descriptor I/O + errno FFI used by the assembled stdlib
/// (`glyim_stdout_write`, `glyim_errno`, …). Called from `--emit=exec`
/// binaries linked against this crate.
pub mod io;

// ---------------------------------------------------------------------------
// Async executor (Phase 5 MVP)
// ---------------------------------------------------------------------------

pub mod async_runtime;
/// Single-reactor-thread I/O readiness dispatcher (plan §P2-2).
pub mod reactor;

#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------
// T014-PATCHED-RUNTIME [STD-2]: real atomic operations
// ---------------------------------------------------------------------------
//
// The .g stdlib's `AtomicBool`/`AtomicUsize`/`AtomicU8` types previously did
// non-atomic loads/stores, so `fetch_add`/`compare_exchange` were racy (two
// threads could both win a CAS). These FFI entry points expose genuine
// `std::sync::atomic` operations so the .g wrappers become correct. The .g
// caller passes a pointer to its `UnsafeCell<u8/usize>` payload; the
// pointer is reinterpreted as an `AtomicU8`/`AtomicUsize` at the boundary
// (same size, same alignment, same layout guarantee from `#[repr(transparent)]`
// on Rust's atomics).

use std::sync::atomic::{
    AtomicU8 as RtAtomicU8, AtomicUsize as RtAtomicUsize, Ordering as RtOrdering,
};

/// T014-PATCHED-RUNTIME: atomic load of a `u8`.
///
/// # Safety
/// `ptr` must point to a live, 1-byte aligned `u8`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_u8_load(ptr: *const u8) -> u8 {
    if ptr.is_null() {
        return 0;
    }
    unsafe { (*(ptr as *const RtAtomicU8)).load(RtOrdering::SeqCst) }
}

/// T014-PATCHED-RUNTIME: atomic store of a `u8`.
///
/// # Safety
/// `ptr` must point to a live, 1-byte aligned `u8`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_u8_store(ptr: *mut u8, val: u8) {
    if ptr.is_null() {
        return;
    }
    unsafe { (*(ptr as *const RtAtomicU8)).store(val, RtOrdering::SeqCst) };
}

/// T014-PATCHED-RUNTIME: atomic compare-exchange of a `u8`.
///
/// Returns the previous value. On success (`prev == expected`) the new value
/// is stored; on failure the memory is untouched. The caller checks
/// `returned == expected` to know whether the swap happened.
///
/// # Safety
/// `ptr` must point to a live, 1-byte aligned `u8`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_u8_cas(ptr: *mut u8, expected: u8, new: u8) -> u8 {
    if ptr.is_null() {
        return 0;
    }
    match unsafe {
        (*(ptr as *const RtAtomicU8)).compare_exchange(
            expected,
            new,
            RtOrdering::SeqCst,
            RtOrdering::SeqCst,
        )
    } {
        Ok(prev) => prev,
        Err(prev) => prev,
    }
}

/// T014-PATCHED-RUNTIME: atomic fetch-and (`u8` bitwise AND).
///
/// Returns the previous value. Used by `AtomicBool::fetch_and`.
///
/// # Safety
/// `ptr` must point to a live, 1-byte aligned `u8`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_u8_fetch_and(ptr: *mut u8, val: u8) -> u8 {
    if ptr.is_null() {
        return 0;
    }
    unsafe { (*(ptr as *const RtAtomicU8)).fetch_and(val, RtOrdering::SeqCst) }
}

/// T014-PATCHED-RUNTIME: atomic fetch-or (`u8` bitwise OR).
///
/// Returns the previous value. Used by `AtomicBool::fetch_or`.
///
/// # Safety
/// `ptr` must point to a live, 1-byte aligned `u8`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_u8_fetch_or(ptr: *mut u8, val: u8) -> u8 {
    if ptr.is_null() {
        return 0;
    }
    unsafe { (*(ptr as *const RtAtomicU8)).fetch_or(val, RtOrdering::SeqCst) }
}

/// T014-PATCHED-RUNTIME: atomic load of a `usize`.
///
/// # Safety
/// `ptr` must point to a live, `usize`-aligned `usize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_usize_load(ptr: *const usize) -> usize {
    if ptr.is_null() {
        return 0;
    }
    unsafe { (*(ptr as *const RtAtomicUsize)).load(RtOrdering::SeqCst) }
}

/// T014-PATCHED-RUNTIME: atomic store of a `usize`.
///
/// # Safety
/// `ptr` must point to a live, `usize`-aligned `usize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_usize_store(ptr: *mut usize, val: usize) {
    if ptr.is_null() {
        return;
    }
    unsafe { (*(ptr as *const RtAtomicUsize)).store(val, RtOrdering::SeqCst) };
}

/// T014-PATCHED-RUNTIME: atomic compare-and-exchange of a `usize`.
///
/// Returns the *previous* value. The caller checks `prev == expected` to
/// determine success (compare-exchange succeeds iff the prior value
/// equalled `expected`).
///
/// # Safety
/// `ptr` must point to a live, `usize`-aligned `usize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_usize_cas(
    ptr: *mut usize,
    expected: usize,
    new: usize,
) -> usize {
    if ptr.is_null() {
        return 0;
    }
    match unsafe {
        (*(ptr as *const RtAtomicUsize)).compare_exchange(
            expected,
            new,
            RtOrdering::SeqCst,
            RtOrdering::SeqCst,
        )
    } {
        Ok(prev) => prev,
        Err(prev) => prev,
    }
}

/// T014-PATCHED-RUNTIME: atomic fetch-and-add of a `usize`.
///
/// Returns the previous value.
///
/// # Safety
/// `ptr` must point to a live, `usize`-aligned `usize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_usize_fetch_add(ptr: *mut usize, val: usize) -> usize {
    if ptr.is_null() {
        return 0;
    }
    unsafe { (*(ptr as *const RtAtomicUsize)).fetch_add(val, RtOrdering::SeqCst) }
}

/// T014-PATCHED-RUNTIME: atomic fetch-and-sub of a `usize`.
///
/// Returns the previous value.
///
/// # Safety
/// `ptr` must point to a live, `usize`-aligned `usize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_atomic_usize_fetch_sub(ptr: *mut usize, val: usize) -> usize {
    if ptr.is_null() {
        return 0;
    }
    unsafe { (*(ptr as *const RtAtomicUsize)).fetch_sub(val, RtOrdering::SeqCst) }
}

// ---------------------------------------------------------------------------
// T015-PATCHED-RUNTIME [STD-3]: real Condvar via std::sync::Condvar
// ---------------------------------------------------------------------------
//
// The .g stdlib's `Condvar::notify_one`/`notify_all` previously just
// decremented an atomic counter — they never woke anyone, so every waiter
// blocked forever. This registry keeps a real `std::sync::Condvar` per
// user-visible id and routes wait/notify through it.

struct RtCondvar {
    m: std::sync::Mutex<()>,
    c: std::sync::Condvar,
}

static RT_CONDVARS: std::sync::OnceLock<
    std::sync::Mutex<rustc_hash::FxHashMap<usize, std::sync::Arc<RtCondvar>>>,
> = std::sync::OnceLock::new();
static RT_NEXT_CONDVAR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

fn rt_condvars()
-> &'static std::sync::Mutex<rustc_hash::FxHashMap<usize, std::sync::Arc<RtCondvar>>> {
    RT_CONDVARS.get_or_init(|| std::sync::Mutex::new(rustc_hash::FxHashMap::default()))
}

/// T015-PATCHED-RUNTIME: allocate a fresh condvar and return its opaque id.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_condvar_new() -> usize {
    let id = RT_NEXT_CONDVAR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let handle = std::sync::Arc::new(RtCondvar {
        m: std::sync::Mutex::new(()),
        c: std::sync::Condvar::new(),
    });
    if let Ok(mut t) = rt_condvars().lock() {
        t.insert(id, handle);
    }
    id
}

/// T015-PATCHED-RUNTIME: block until notified.
///
/// Returns `0` on success, `-1` if the id is unknown.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_condvar_wait(id: usize) -> i32 {
    let handle = match rt_condvars().lock().ok().and_then(|t| t.get(&id).cloned()) {
        Some(h) => h,
        None => return -1,
    };
    match handle.m.lock() {
        Ok(guard) => {
            // `Condvar::wait` returns the reacquired `MutexGuard`; we
            // hold no invariant across the wait, so drop it immediately.
            drop(handle.c.wait(guard));
            0
        }
        Err(_) => -1,
    }
}

/// T015-PATCHED-RUNTIME: wake one waiter.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_condvar_notify_one(id: usize) -> i32 {
    match rt_condvars().lock().ok().and_then(|t| t.get(&id).cloned()) {
        Some(h) => {
            h.c.notify_one();
            0
        }
        None => -1,
    }
}

/// T015-PATCHED-RUNTIME: wake all waiters.
#[unsafe(no_mangle)]
pub extern "C" fn glyim_condvar_notify_all(id: usize) -> i32 {
    match rt_condvars().lock().ok().and_then(|t| t.get(&id).cloned()) {
        Some(h) => {
            h.c.notify_all();
            0
        }
        None => -1,
    }
}

/// Validate that `len` bytes at `ptr` are well-formed UTF-8. Returns 1 if
/// valid, 0 otherwise (or if `ptr` is null with a nonzero length). Used by
/// `String::from_utf8`'s inline lowering.
///
/// # Safety
/// `ptr` must be valid for `len` bytes (may be null when `len == 0`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_str_is_utf8(ptr: *const u8, len: usize) -> i32 {
    if len == 0 {
        return 1;
    }
    if ptr.is_null() {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    i32::from(std::str::from_utf8(slice).is_ok())
}

/// Byte-for-byte equality of two `&str` / `String` `{ptr, len}` fat
/// pointers. Used by codegen's `==` / `!=` on string operands; the
/// language has no `PartialEq for str` impl in the surface stdlib yet,
/// so the operator lowering reaches for this intrinsic directly (mirrors
/// how `glyim_str_is_utf8` is declared on demand).
///
/// # Safety
/// `l_ptr` / `r_ptr` must point at valid read-only buffers of `l_len` /
/// `r_len` bytes. Both may be null iff the corresponding length is 0
/// (empty string case). The caller (codegen) reads the fields from
/// properly-typed `{ptr, len}` structs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_str_eq(
    l_ptr: *const u8,
    l_len: usize,
    r_ptr: *const u8,
    r_len: usize,
) -> i32 {
    if l_len != r_len {
        return 0;
    }
    if l_len == 0 {
        return 1;
    }
    // SAFETY: caller guarantees both pointers are valid for `l_len` bytes
    // (equal to `r_len` at this point).
    let l_slice = unsafe { std::slice::from_raw_parts(l_ptr, l_len) };
    let r_slice = unsafe { std::slice::from_raw_parts(r_ptr, r_len) };
    i32::from(l_slice == r_slice)
}

/// LSP/format FFI: allocate a `{ptr, len}` String from raw bytes.
///
/// Writes 16 bytes (pointer then length, both native-endian) to `out`.
/// The language's `TyKind::String` lowers to exactly this `{ptr, i64}`
/// layout (see `glyim-codegen-llvm/src/types.rs`).
///
/// # Safety
/// `out` must point to 16 writable bytes; `src` must be valid for `len`
/// bytes (may be null when `len == 0`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_string_from_bytes(src: *const u8, len: usize, out: *mut u8) {
    if out.is_null() {
        return;
    }
    let (ptr, _) = if len == 0 {
        (std::ptr::null_mut::<u8>(), 0usize)
    } else {
        let alloc = glyim_alloc(len, 1);
        unsafe { std::ptr::copy_nonoverlapping(src, alloc, len) };
        (alloc, len)
    };
    // `String` layout is `{ ptr, capacity, len }` (it wraps a `Vec<u8>`,
    // itself `{ ptr, capacity } + len`). Write ptr at 0, capacity at 8
    // (== len, since we never over-allocate), len at 16.
    unsafe {
        std::ptr::write_unaligned(out as *mut *mut u8, ptr);
        std::ptr::write_unaligned(out.add(8) as *mut usize, len);
        std::ptr::write_unaligned(out.add(16) as *mut usize, len);
    }
}

/// Format FFI: append `add_len` bytes to the String whose `{ptr, len}` header
/// lives at `str_header`, reallocating as needed and writing the updated
/// header back.
///
/// # Safety
/// `str_header` must point to 16 readable+writable bytes holding a valid
/// `{ptr, len}` produced by `glyim_string_from_bytes` (or zero-initialized);
/// `add` must be valid for `add_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_string_push_str(
    str_header: *mut u8,
    add: *const u8,
    add_len: usize,
) {
    if str_header.is_null() || add_len == 0 {
        return;
    }
    // `String` layout is `{ ptr, capacity, len }`; read/write len at offset
    // 16, not 8 (which is capacity — reading it as len gave a bogus value).
    let old_ptr = unsafe { std::ptr::read_unaligned(str_header as *const *mut u8) };
    let old_len = unsafe { std::ptr::read_unaligned(str_header.add(16) as *const usize) };
    let new_len = old_len + add_len;
    let new_ptr = glyim_alloc(new_len, 1);
    if old_len > 0 && !old_ptr.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(old_ptr, new_ptr, old_len) };
    }
    unsafe { std::ptr::copy_nonoverlapping(add, new_ptr.add(old_len), add_len) };
    unsafe {
        std::ptr::write_unaligned(str_header as *mut *mut u8, new_ptr);
        std::ptr::write_unaligned(str_header.add(8) as *mut usize, new_len);
        std::ptr::write_unaligned(str_header.add(16) as *mut usize, new_len);
    }
}

/// Allocate a `Vec<T>` header (`{ptr, cap, len}` at bytes 0/8/16) with
/// room for `cap` elements of `elem_size` bytes, written to
/// `vec_header`. Backs `Vec::with_capacity` lowering; the LLVM backend
/// previously left the method unimplemented (`KNOWN_GAPS` §6 P1-C2).
///
/// # Safety
/// `vec_header` must point to 24 writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_vec_with_capacity(
    vec_header: *mut u8,
    cap: usize,
    elem_size: usize,
) {
    // SAFETY: caller guarantees `vec_header` is valid for 24 bytes.
    unsafe {
        if cap == 0 || elem_size == 0 {
            std::ptr::write_unaligned(vec_header as *mut *mut u8, std::ptr::null_mut());
            std::ptr::write_unaligned(vec_header.add(8) as *mut usize, 0);
            std::ptr::write_unaligned(vec_header.add(16) as *mut usize, 0);
            return;
        }
        let total = match cap.checked_mul(elem_size) {
            Some(t) => t,
            None => return,
        };
        let new_buf = glyim_alloc(total, 8);
        std::ptr::write_unaligned(vec_header as *mut *mut u8, new_buf);
        std::ptr::write_unaligned(
            vec_header.add(8) as *mut usize,
            if new_buf.is_null() { 0 } else { cap },
        );
        std::ptr::write_unaligned(vec_header.add(16) as *mut usize, 0);
    }
}

/// Append one `elem_size`-byte element to the `Vec<T>` whose 24-byte header
/// lives at `vec_header`. The layout is `{ buf: {ptr, cap}, len }`:
/// - ptr at byte 0,
/// - cap at byte 8,
/// - len at byte 16.
///
/// Grows the underlying buffer via `glyim_alloc` / `glyim_dealloc` when full
/// (`cap == len`). The growth policy is `(len+1).next_power_of_two().max(8)`,
/// mirroring `RawVec::reserve` in the stdlib.
///
/// # Safety
/// `vec_header` must point to 24 writable bytes holding a valid `{ptr, cap, len}`
/// produced by `Vec::new()` (zero-initialized) or a prior `glyim_vec_push`;
/// `elem` must be valid for `elem_size` bytes and its byte representation must
/// be trivially copyable into the new slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_vec_push(vec_header: *mut u8, elem: *const u8, elem_size: usize) {
    if vec_header.is_null() || elem_size == 0 {
        return;
    }
    let ptr = unsafe { std::ptr::read_unaligned(vec_header as *const *mut u8) };
    let cap = unsafe { std::ptr::read_unaligned(vec_header.add(8) as *const usize) };
    let len = unsafe { std::ptr::read_unaligned(vec_header.add(16) as *const usize) };

    // Grow if full. Element alignment is taken as 8 for the allocation, which
    // is conservative enough for every primitive element type this compiler
    // currently monomorphizes; grow policy mirrors RawVec::reserve.
    let new_cap = if len < cap {
        cap
    } else {
        let nc = (len + 1).next_power_of_two().max(8);
        let new_buf = glyim_alloc(nc * elem_size, 8);
        if new_buf.is_null() {
            // Allocation failure: nothing to do beyond not corrupting state.
            return;
        }
        if len > 0 && !ptr.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(ptr, new_buf, len * elem_size);
            }
            unsafe {
                glyim_dealloc(ptr, cap * elem_size, 8);
            }
        }
        unsafe {
            std::ptr::write_unaligned(vec_header as *mut *mut u8, new_buf);
            std::ptr::write_unaligned(vec_header.add(8) as *mut usize, nc);
        }
        nc
    };
    let _ = new_cap;

    // Write element at ptr[len * elem_size].
    let buf = unsafe { std::ptr::read_unaligned(vec_header as *const *mut u8) };
    unsafe {
        std::ptr::copy_nonoverlapping(elem, buf.add(len * elem_size), elem_size);
        std::ptr::write_unaligned(vec_header.add(16) as *mut usize, len + 1);
    }
}

/// Remove the element at `index` from the `Vec<T>` whose 24-byte
/// `{ptr, cap, len}` header lives at `vec_header`, writing the removed
/// element's bytes to `out`. Elements after `index` are shifted down by
/// one `elem_size` slot (memmove) and the length word is decremented.
/// Capacity is retained. Out-of-range `index` is a no-op (the stdlib
/// would panic; we leave that to a future panic path rather than
/// corrupting the buffer).
///
/// # Safety
/// `vec_header` must point to 24 writable bytes holding a valid header;
/// `out` must be valid for `elem_size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_vec_remove(
    vec_header: *mut u8,
    index: usize,
    elem_size: usize,
    out: *mut u8,
) {
    if vec_header.is_null() || elem_size == 0 || out.is_null() {
        return;
    }
    let ptr = unsafe { std::ptr::read_unaligned(vec_header as *const *mut u8) };
    let len = unsafe { std::ptr::read_unaligned(vec_header.add(16) as *const usize) };
    if index >= len || ptr.is_null() {
        return;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(ptr.add(index * elem_size), out, elem_size);
    }
    let remaining = len - index - 1;
    if remaining > 0 {
        unsafe {
            std::ptr::copy(
                ptr.add((index + 1) * elem_size),
                ptr.add(index * elem_size),
                remaining * elem_size,
            );
        }
    }
    unsafe {
        std::ptr::write_unaligned(vec_header.add(16) as *mut usize, len - 1);
    }
}

/// Pop the last element of the `Vec<T>` whose 24-byte `{ptr, cap, len}`
/// header lives at `vec_header`, writing its bytes to `out`. Decrements the
/// length word when non-empty; a no-op on an empty vector (the caller emits
/// the `Option::None` discriminant separately). Capacity is retained.
///
/// # Safety
/// `vec_header` must point to 24 writable bytes holding a valid header;
/// `out` must be valid for `elem_size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_vec_pop(vec_header: *mut u8, elem_size: usize, out: *mut u8) {
    if vec_header.is_null() || elem_size == 0 || out.is_null() {
        return;
    }
    let ptr = unsafe { std::ptr::read_unaligned(vec_header as *const *mut u8) };
    let len = unsafe { std::ptr::read_unaligned(vec_header.add(16) as *const usize) };
    if len == 0 || ptr.is_null() {
        return;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(ptr.add((len - 1) * elem_size), out, elem_size);
        std::ptr::write_unaligned(vec_header.add(16) as *mut usize, len - 1);
    }
}

/// Insert `elem` at `index` in the `Vec<T>` whose header lives at
/// `vec_header`. Grows the buffer (via `glyim_alloc` / `glyim_dealloc`) when
/// full, shifts the tail up by one slot (`memmove`), writes the element, and
/// increments the length. `index > len` is a no-op.
///
/// # Safety
/// `vec_header` must point to 24 writable bytes holding a valid header;
/// `elem` must be valid for `elem_size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_vec_insert(
    vec_header: *mut u8,
    index: usize,
    elem: *const u8,
    elem_size: usize,
) {
    if vec_header.is_null() || elem_size == 0 || elem.is_null() {
        return;
    }
    let mut ptr = unsafe { std::ptr::read_unaligned(vec_header as *const *mut u8) };
    let mut cap = unsafe { std::ptr::read_unaligned(vec_header.add(8) as *const usize) };
    let len = unsafe { std::ptr::read_unaligned(vec_header.add(16) as *const usize) };
    if index > len {
        return;
    }
    if len == cap {
        let nc = (len + 1).next_power_of_two().max(8);
        let new_buf = glyim_alloc(nc * elem_size, 8);
        if new_buf.is_null() {
            return;
        }
        if len > 0 && !ptr.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(ptr, new_buf, len * elem_size);
            }
            unsafe { glyim_dealloc(ptr, cap * elem_size, 8) };
        }
        ptr = new_buf;
        cap = nc;
        unsafe {
            std::ptr::write_unaligned(vec_header as *mut *mut u8, ptr);
            std::ptr::write_unaligned(vec_header.add(8) as *mut usize, cap);
        }
    }
    let tail = len - index;
    if tail > 0 {
        unsafe {
            std::ptr::copy(
                ptr.add(index * elem_size),
                ptr.add((index + 1) * elem_size),
                tail * elem_size,
            );
        }
    }
    unsafe {
        std::ptr::copy_nonoverlapping(elem, ptr.add(index * elem_size), elem_size);
        std::ptr::write_unaligned(vec_header.add(16) as *mut usize, len + 1);
    }
}

/// Ensure the `Vec<T>` at `vec_header` has capacity for at least
/// `required_cap` elements, growing the buffer if needed. Never shrinks.
///
/// # Safety
/// `vec_header` must point to 24 writable bytes holding a valid header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_vec_reserve(
    vec_header: *mut u8,
    required_cap: usize,
    elem_size: usize,
) {
    if vec_header.is_null() || elem_size == 0 {
        return;
    }
    let ptr = unsafe { std::ptr::read_unaligned(vec_header as *const *mut u8) };
    let cap = unsafe { std::ptr::read_unaligned(vec_header.add(8) as *const usize) };
    let len = unsafe { std::ptr::read_unaligned(vec_header.add(16) as *const usize) };
    if cap >= required_cap {
        return;
    }
    let nc = required_cap.next_power_of_two().max(8);
    let new_buf = glyim_alloc(nc * elem_size, 8);
    if new_buf.is_null() {
        return;
    }
    if len > 0 && !ptr.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(ptr, new_buf, len * elem_size);
        }
        unsafe { glyim_dealloc(ptr, cap * elem_size, 8) };
    }
    unsafe {
        std::ptr::write_unaligned(vec_header as *mut *mut u8, new_buf);
        std::ptr::write_unaligned(vec_header.add(8) as *mut usize, nc);
    }
}

/// Copy the slice `{slice_ptr, len}` into a fresh `Vec<T>` at `out`.
/// Allocates `len * elem_size` bytes (capacity == length) and memcpys the
/// elements. A zero-length slice produces a null buffer / zero capacity.
///
/// # Safety
/// `slice_ptr` must be valid for `len * elem_size` bytes (or `len == 0`);
/// `out` must be valid for 24 writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyim_slice_to_vec(
    slice_ptr: *const u8,
    len: usize,
    elem_size: usize,
    out: *mut u8,
) {
    if out.is_null() {
        return;
    }
    let buf = if len == 0 || elem_size == 0 {
        std::ptr::null_mut::<u8>()
    } else {
        let b = glyim_alloc(len * elem_size, 8);
        if !b.is_null() && !slice_ptr.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(slice_ptr, b, len * elem_size);
            }
        }
        b
    };
    unsafe {
        std::ptr::write_unaligned(out as *mut *mut u8, buf);
        std::ptr::write_unaligned(out.add(8) as *mut usize, len);
        std::ptr::write_unaligned(out.add(16) as *mut usize, len);
    }
}
