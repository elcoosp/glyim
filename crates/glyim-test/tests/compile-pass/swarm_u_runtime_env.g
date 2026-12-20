// RUNTIME-FFI-ENV positive fixture: the environment FFI family (17 symbols:
// variables, command-line args, cwd, executable path, home and temp
// directories) is declared with its raw extern "C" signatures and every
// entry point is called once, so the whole surface type-checks on the GAM
// backend without linking or executing any OS call. Names are passed as
// `(ptr, len)` pairs, out-parameters as raw pointers and byte buffers as
// `(ptr, cap)` pairs, exactly as the runtime exports them.
//@ mode: compile-pass
//@ feature: RUNTIME-FFI-ENV, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    fn glyim_env_var(
        name: *const u8,
        name_len: usize,
        out_ptr: *mut *mut u8,
        out_len: *mut usize,
    ) -> i32;
    fn glyim_env_var_buf(name: *const u8, name_len: usize, buf: *mut u8, cap: usize) -> isize;
    fn glyim_env_set_var(
        name: *const u8,
        name_len: usize,
        value: *const u8,
        value_len: usize,
    ) -> i32;
    fn glyim_env_remove_var(name: *const u8, name_len: usize) -> i32;
    fn glyim_env_vars_count() -> usize;
    fn glyim_env_vars_get(
        index: usize,
        key_buf: *mut u8,
        key_cap: usize,
        val_buf: *mut u8,
        val_cap: usize,
    ) -> i32;
    fn glyim_env_args_count() -> usize;
    fn glyim_env_args_get(index: usize, out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
    fn glyim_env_args_get_buf(index: usize, buf: *mut u8, cap: usize) -> isize;
    fn glyim_env_current_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
    fn glyim_env_current_dir_buf(buf: *mut u8, cap: usize) -> isize;
    fn glyim_env_current_exe(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
    fn glyim_env_current_exe_buf(buf: *mut u8, cap: usize) -> isize;
    fn glyim_env_home_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
    fn glyim_env_home_dir_buf(buf: *mut u8, cap: usize) -> isize;
    fn glyim_env_temp_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
    fn glyim_env_temp_dir_buf(buf: *mut u8, cap: usize) -> isize;
    fn glyim_free_cstr(ptr: *mut u8);
}

fn main() -> i32 {
    let name = "GLYIM_SWARM_ENV";
    let value = "1";
    let name_len = name.len();
    let value_len = value.len();
    // Out-parameters: the runtime writes through these pointers, so null
    // values type-check the signatures without touching memory at run time.
    let out_ptr: *mut *mut u8 = 0usize as *mut *mut u8;
    let out_len: *mut usize = 0usize as *mut usize;
    // Byte buffers for the buffer-ABI variants: also passed as null with a
    // zero capacity, which the runtime rejects without writing.
    let buf: *mut u8 = 0usize as *mut u8;

    let mut total: i32 = 0;

    total = total + unsafe { glyim_env_set_var(name.as_ptr(), name_len, value.as_ptr(), value_len) };
    total = total + unsafe { glyim_env_var(name.as_ptr(), name_len, out_ptr, out_len) };
    total = total + unsafe { glyim_env_var_buf(name.as_ptr(), name_len, buf, 0usize) as i32 };
    total = total + unsafe { glyim_env_remove_var(name.as_ptr(), name_len) };

    let vars: usize = unsafe { glyim_env_vars_count() };
    total = total + unsafe { glyim_env_vars_get(0usize, buf, 0usize, buf, 0usize) };
    let args: usize = unsafe { glyim_env_args_count() };
    total = total + unsafe { glyim_env_args_get(0usize, out_ptr, out_len) };
    total = total + unsafe { glyim_env_args_get_buf(0usize, buf, 0usize) as i32 };

    total = total + unsafe { glyim_env_current_dir(out_ptr, out_len) };
    total = total + unsafe { glyim_env_current_dir_buf(buf, 0usize) as i32 };
    total = total + unsafe { glyim_env_current_exe(out_ptr, out_len) };
    total = total + unsafe { glyim_env_current_exe_buf(buf, 0usize) as i32 };
    total = total + unsafe { glyim_env_home_dir(out_ptr, out_len) };
    total = total + unsafe { glyim_env_home_dir_buf(buf, 0usize) as i32 };
    total = total + unsafe { glyim_env_temp_dir(out_ptr, out_len) };
    total = total + unsafe { glyim_env_temp_dir_buf(buf, 0usize) as i32 };

    unsafe { glyim_free_cstr(buf) };

    let _ = (total, vars, args);
    42
}
