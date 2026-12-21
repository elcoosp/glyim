// RUNTIME-FFI-ENV backend-agnostic run-pass fixture.
//
// Unlike swarm_ab_runtime_env_run.g, which asserts the GAM interpreter's
// zero-substitution for *unmodelled* pointer-out externs (a fidelity gap
// that legitimately differs from native execution), this fixture only uses
// entry points whose semantics agree on both backends: `glyim_env_set_var`,
// `glyim_env_remove_var`, `glyim_env_vars_count`, and the buffer-ABI getter
// `glyim_env_var_buf` (signatures as in swarm_u_runtime_env.g). The GAM
// interpreter models all four against the process environment (plus its
// local overrides), and the native runtime implements the same contract,
// so the facts asserted here -- set succeeds, the variable count grows by
// exactly one for a previously-absent name, the buffer getter returns the
// value's length and bytes, and after removal the getter reports -1 --
// hold identically under `gam` and `llvm`. Each failed check returns a
// distinct small exit code; reaching the end returns 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-ENV, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
extern "C" {
    fn glyim_env_var_buf(name: *const u8, name_len: usize, buf: *mut u8, cap: usize) -> isize;
    fn glyim_env_set_var(
        name: *const u8,
        name_len: usize,
        value: *const u8,
        value_len: usize,
    ) -> i32;
    fn glyim_env_remove_var(name: *const u8, name_len: usize) -> i32;
    fn glyim_env_vars_count() -> usize;
}

fn main() -> i32 {
    let name = "GLYIM_SWARM_AE_RUNTIME_ENV_NATIVE_9F3K";
    let value = "42";
    let name_len = name.len();
    let value_len = value.len();
    let mut buf = Vec::with_capacity(64);

    // Start from a known-absent variable (the name is deliberately obscure).
    let rm0: i32 = unsafe { glyim_env_remove_var(name.as_ptr(), name_len) };
    if rm0 != 0 { return 1; }

    let before: usize = unsafe { glyim_env_vars_count() };

    // Set the variable; success is 0 on both backends.
    let set_rc: i32 = unsafe { glyim_env_set_var(name.as_ptr(), name_len, value.as_ptr(), value_len) };
    if set_rc != 0 { return 2; }

    // A previously-absent name grows the environment by exactly one entry.
    let after: usize = unsafe { glyim_env_vars_count() };
    if after != before + 1usize { return 3; }

    // Get round-trip: the buffer getter returns the value length (2) and
    // writes the bytes '4', '2'.
    let n: isize = unsafe { glyim_env_var_buf(name.as_ptr(), name_len, buf.as_mut_ptr(), buf.capacity()) };
    if n != 2isize { return 4; }
    unsafe { buf.set_len(n as usize); }
    if buf[0] != 52u8 { return 5; }
    if buf[1] != 50u8 { return 6; }

    // After removal the getter must report the variable as absent (-1).
    let rm1: i32 = unsafe { glyim_env_remove_var(name.as_ptr(), name_len) };
    if rm1 != 0 { return 7; }
    let gone: isize = unsafe { glyim_env_var_buf(name.as_ptr(), name_len, buf.as_mut_ptr(), buf.len()) };
    if gone != -1isize { return 8; }

    42
}
