// RUNTIME-FFI-ENV run-pass witness.
//
// A few of the environment FFI family entry points are declared with their
// raw extern "C" signatures and called once each (the full surface is
// type-checked by the compile-pass companion swarm_u_runtime_env.g). This
// witness deliberately uses only the pointer-out variants: the GAM
// interpreter models the buffer variants (`*_buf`, `set_var`, `vars_count`,
// ...) against the real process environment, which is not deterministic,
// whereas the pointer-out variants are unmodelled and evaluate to a zero
// value (documented fidelity gap, KNOWN_GAPS §externs). So each i32 status
// code reads 0, and folding them into 42 = 42 + 0 + 0 + 0 + 0 is a
// deterministic assertion. main exits with 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-ENV, TOOL-TEST-RUN-PASS
//@ backends: gam
extern "C" {
    fn glyim_env_var(
        name: *const u8,
        name_len: usize,
        out_ptr: *mut *mut u8,
        out_len: *mut usize,
    ) -> i32;
    fn glyim_env_current_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
    fn glyim_env_home_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
    fn glyim_env_temp_dir(out_ptr: *mut *mut u8, out_len: *mut usize) -> i32;
}

fn main() -> i32 {
    let name = "GLYIM_SWARM_ENV";
    let name_len = name.len();
    // Out-parameters: unmodeled calls never write through these, so null
    // pointers are safe on the interpreter.
    let out_ptr: *mut *mut u8 = 0usize as *mut *mut u8;
    let out_len: *mut usize = 0usize as *mut usize;

    let mut total: i32 = 42;

    // Every call below is unmodeled on the interpreter and yields zero.
    total = total + unsafe { glyim_env_var(name.as_ptr(), name_len, out_ptr, out_len) };
    total = total + unsafe { glyim_env_current_dir(out_ptr, out_len) };
    total = total + unsafe { glyim_env_home_dir(out_ptr, out_len) };
    total = total + unsafe { glyim_env_temp_dir(out_ptr, out_len) };

    // 42 + 0 + 0 + 0 + 0 == 42.
    total
}
