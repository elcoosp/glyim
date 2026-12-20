// RUNTIME-FFI-FS positive fixture: the file-system FFI family (14 symbols,
// all `glyim_fs_*`) is declared with its raw extern "C" signatures and every
// entry point is called once, so the whole surface type-checks on the GAM
// backend without linking or executing any OS call. Paths are passed as
// `(ptr, len)` pairs and out-parameters as raw pointers, exactly as the
// runtime exports them.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-FS, TOOL-TEST-COMPILE-PASS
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
    let renamed = "/tmp/glyim-swarm-fs-renamed";
    let path_len = path.len();
    let renamed_len = renamed.len();
    // Out-parameters: the runtime writes through these pointers, so a null
    // value type-checks the signature without touching memory at run time.
    let out_size: *mut u64 = 0usize as *mut u64;
    let out_meta: *mut u8 = 0usize as *mut u8;

    let fd: i32 = unsafe { glyim_fs_open(path.as_ptr(), path_len, 0u32) };
    let mut total: i32 = 0;
    total = total + unsafe { glyim_fs_flush(fd) };
    total = total + unsafe { glyim_fs_metadata(path.as_ptr(), path_len, out_size) };
    total = total + unsafe { glyim_fs_metadata_fd(fd, out_meta) };
    total = total + unsafe { glyim_fs_symlink_metadata(path.as_ptr(), path_len, out_meta) };
    total = total + unsafe { glyim_fs_truncate(path.as_ptr(), path_len, 0u64) };
    total =
        total + unsafe { glyim_fs_rename(path.as_ptr(), path_len, renamed.as_ptr(), renamed_len) };
    total = total + unsafe { glyim_fs_create_dir(path.as_ptr(), path_len) };
    total = total + unsafe { glyim_fs_create_dir_all(path.as_ptr(), path_len) };
    total = total + unsafe { glyim_fs_remove_file(path.as_ptr(), path_len) };
    total = total + unsafe { glyim_fs_remove_dir(path.as_ptr(), path_len) };
    total = total + unsafe { glyim_fs_remove_dir_all(path.as_ptr(), path_len) };
    total =
        total + unsafe { glyim_fs_canonicalize(path.as_ptr(), path_len, out_meta, 0usize) as i32 };
    total = total + unsafe { glyim_fs_close(fd) };
    let _ = total;
    42
}
