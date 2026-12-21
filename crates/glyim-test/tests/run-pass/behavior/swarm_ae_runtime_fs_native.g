// RUNTIME-FFI-FS backend-agnostic (native + GAM) run-pass witness.
//
// Intent: exercise glyim_fs_open / glyim_fs_metadata / glyim_fs_close
// against a path that does not exist, using only assertions whose truth
// agrees on both backends -- no real file is ever created, opened
// successfully, or deleted (flags are RDONLY with no CREAT, and the
// metadata/close calls below are read-only / bogus-fd operations).
//
// Return-class agreement (crates/glyim-runtime/src/fs.rs):
//   * LLVM/native: the real runtime maps ENOENT to FS_ENOENT (-2), so
//     open(nonexistent) < 0, metadata(nonexistent) < 0 and does not write
//     *out_size on failure, and close of the resulting non-fd is
//     FS_EBADF (-4) < 0.
//   * GAM/interpreter: these externs are unmodeled OS calls, so they
//     evaluate to 0 and never write through the out-pointer
//     (KNOWN_GAPS section externs).
// Hence "<= 0" is the common return class on both backends, and the
// out_size sentinel is untouched on both. Asserting an exact code
// (e.g. fd < 0, or fd == 0) would pass on only one backend, so this
// fixture deliberately asserts the unified class instead: on any
// backend where that class breaks, main returns a distinct failure
// code instead of 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-FS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
extern "C" {
    fn glyim_fs_open(path: *const u8, path_len: usize, flags: u32) -> i32;
    fn glyim_fs_close(fd: i32) -> i32;
    fn glyim_fs_metadata(path: *const u8, path_len: usize, out_size: *mut u64) -> i32;
}

fn main() -> i32 {
    // Nonexistent path: never created (open is read-only, below).
    let path = "/tmp/glyim-swarm-ae-runtime-fs-native-nonexistent-9f3a";
    let path_len = path.len();

    // Native: FS_ENOENT (-2). GAM: unmodeled extern -> 0. Both satisfy <= 0.
    let fd: i32 = unsafe { glyim_fs_open(path.as_ptr(), path_len, 0u32) };
    if fd > 0 {
        return 1;
    }

    // Native: FS_ENOENT (-2) and *out_size untouched on failure.
    // GAM: 0 and no write through the pointer. Sentinel must survive.
    let mut out_size: u64 = 777u64;
    let meta: i32 = unsafe { glyim_fs_metadata(path.as_ptr(), path_len, &mut out_size) };
    if meta > 0 {
        return 2;
    }
    if out_size != 777u64 {
        return 3;
    }

    // Closing the failed-open result: native FS_EBADF (-4), GAM 0.
    // Both satisfy <= 0; no real descriptor is closed on either backend.
    let closed: i32 = unsafe { glyim_fs_close(fd) };
    if closed > 0 {
        return 4;
    }

    42
}
