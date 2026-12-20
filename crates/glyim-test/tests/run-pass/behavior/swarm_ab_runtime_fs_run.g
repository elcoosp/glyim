// RUNTIME-FFI-FS run-pass witness.
//
// A few file-system FFI entry points are declared with their raw extern "C"
// signatures and called once each. The GAM interpreter does not model OS
// file-system calls, so an unmodeled extern call evaluates to a zero value
// (documented fidelity gap, KNOWN_GAPS §externs). Every call below therefore
// returns 0; we assert that observed value and exit with 12 to prove main ran
// to completion with the expected results.
//@ mode: run-pass
//@ expect-exit: 12
//@ feature: RUNTIME-FFI-FS, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_fs_open(path: *const u8, path_len: usize, flags: u32) -> i32;
    fn glyim_fs_metadata(path: *const u8, path_len: usize, out_size: *mut u64) -> i32;
    fn glyim_fs_close(fd: i32) -> i32;
}

fn main() -> i32 {
    let path = "/tmp/glyim-swarm-fs-run";
    let path_len = path.len();
    // Out-parameter pointer: null, since the unmodeled call never writes.
    let out_size: *mut u64 = 0usize as *mut u64;

    let fd: i32 = unsafe { glyim_fs_open(path.as_ptr(), path_len, 0u32) };
    // Unmodeled extern -> zero; assert the observed value.
    if fd != 0 {
        return 1;
    }
    let meta: i32 = unsafe { glyim_fs_metadata(path.as_ptr(), path_len, out_size) };
    if meta != 0 {
        return 2;
    }
    let closed: i32 = unsafe { glyim_fs_close(fd) };
    if closed != 0 {
        return 3;
    }
    12
}
