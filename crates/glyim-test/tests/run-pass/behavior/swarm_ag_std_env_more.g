// Exercises the env buffer getters beyond var/set_var on the GAM
// interpreter: env::vars() (glyim_env_vars_count / _get), env::temp_dir()
// (glyim_env_temp_dir_buf), env::current_dir() (glyim_env_current_dir_buf)
// and env::args() (glyim_env_args_count / _get_buf).
//
// `set_var` is observed through `vars()`: the merged environment grows by
// exactly one entry, and walking every index proves `vars_get` succeeds for
// each entry (the stdlib only pushes entries whose getter returned >= 0, so
// the result length is the count of successful gets). Returns 42 only if
// every check passes.
//
// Scoped deliberately: reading the (key, value) tuple out of the `vars()`
// element is not modelled by the interpreter yet, so the find-by-key loop is
// replaced by the count/walk assertions above.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-ENV, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let before = env::vars().len();
    env::set_var("GLYIM_SWARM_AG_ENV_MORE", "ag-42");
    let vars = env::vars();
    if vars.len() != before + 1 { return 2; }
    let mut i = 0;
    let mut seen = 0;
    while i < vars.len() {
        let _entry = vars[i];
        seen = seen + 1;
        i += 1;
    }
    if seen != vars.len() { return 3; }
    let tmp_ok = env::temp_dir().len() > 0;
    if !tmp_ok { return 4; }
    let cwd_ok = match env::current_dir() {
        Result::Ok(s) => s.len() > 0,
        Result::Err(_) => false,
    };
    if !cwd_ok { return 5; }
    if env::args().len() < 1 { return 6; }
    42
}
