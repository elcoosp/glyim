// RUNTIME-FFI-ENV negative fixture: the environment FFI family is declared
// with its raw extern "C" signatures (the same surface as the compile-pass
// companion swarm_u_runtime_env.g) and two entry points are then called with
// the wrong argument count: too few for glyim_env_var (4 parameters) and too
// many for glyim_env_var_buf (4 parameters). The arity guard in typeck is the
// part of the FFI call check that currently rejects programs, so it is the
// honest witness here; a wrong *type* alone is not diagnosed yet.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-ENV, TOOL-TEST-COMPILE-FAIL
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
    let name_len = name.len();
    let out_ptr: *mut *mut u8 = 0usize as *mut *mut u8;
    let out_len: *mut usize = 0usize as *mut usize;
    let buf: *mut u8 = 0usize as *mut u8;

    // Too few arguments: glyim_env_var declares four parameters.
    unsafe { glyim_env_var(name.as_ptr(), name_len) }; //~ ERROR this function takes 4 argument(s) but 2 were supplied
    // Too many arguments: glyim_env_var_buf declares four parameters.
    unsafe { glyim_env_var_buf(name.as_ptr(), name_len, buf, 0usize, buf) }; //~ ERROR this function takes 4 argument(s) but 5 were supplied
    0
}
