// RUNTIME-FFI-FS negative fixture: the file-system FFI family is declared
// with its raw extern "C" signatures, then called with the wrong argument
// types. A scalar where a raw pointer is expected is a hard type error.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-FS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_fs_open(path: *const u8, path_len: usize, flags: u32) -> i32;
    fn glyim_fs_close(fd: i32) -> i32;
    fn glyim_fs_flush(fd: i32) -> i32;
    fn glyim_fs_metadata(path: *const u8, path_len: usize, out_size: *mut u64) -> i32;
    fn glyim_fs_metadata_fd(fd: i32, out: *mut u8) -> i32;
    fn glyim_fs_symlink_metadata(path: *const u8, path_len: usize, out: *mut u8) -> i32;
    fn glyim_fs_truncate(path: *const u8, path_len: usize, size: u64) -> i32;
    fn glyim_fs_rename(
        old_path: *const u8,
        old_len: usize,
        new_path: *const u8,
        new_len: usize,
    ) -> i32;
    fn glyim_fs_remove_file(path: *const u8, path_len: usize) -> i32;
    fn glyim_fs_remove_dir(path: *const u8, path_len: usize) -> i32;
    fn glyim_fs_remove_dir_all(path: *const u8, path_len: usize) -> i32;
    fn glyim_fs_create_dir(path: *const u8, path_len: usize) -> i32;
    fn glyim_fs_create_dir_all(path: *const u8, path_len: usize) -> i32;
    fn glyim_fs_canonicalize(
        path: *const u8,
        path_len: usize,
        out_buf: *mut u8,
        out_buf_len: usize,
    ) -> isize;
}

fn main() -> i32 {
    let path = "/tmp/glyim-swarm-fs";
    // glyim_fs_close wants an i32 fd, not the path string.
    let rc: i32 = unsafe { glyim_fs_close(path) }; //~ ERROR mismatched types
    let _ = rc;
    // glyim_fs_close takes exactly one i32 fd argument.
    let fd: i32 = unsafe { glyim_fs_close(1i32, 2i32) }; //~ ERROR this function takes 1 argument
    fd
}
