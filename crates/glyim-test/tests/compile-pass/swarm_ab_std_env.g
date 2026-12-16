// Compile-pass rung (L1) for STD-STD-ENV / RUNTIME-FFI-ENV: the `env`
// module is part of the assembled stdlib under `--with-stdlib`, so its
// functions resolve in the value namespace and type-check.
//
// Runtime execution is out of scope here: the GAM interpreter does not
// model the `glyim_env_*` extern hooks yet (it substitutes zero values),
// and the LLVM backend rejects `Vec::with_capacity` used by the env
// bodies (KNOWN_GAPS §6 P1-C2). This fixture therefore pins resolution +
// type checking only.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-ENV, TOOL-TEST-COMPILE-PASS
//@ backends: gam

fn main() {
    let path = env::var("PATH");
    match path {
        Result::Ok(value) => {
            let _ = value;
        }
        Result::Err(message) => {
            let _ = message;
        }
    }
    env::set_var("GLYIM_AB_STD_ENV", "1");
    env::remove_var("GLYIM_AB_STD_ENV");
    let arguments = env::args();
    let _ = arguments;
    let _variables = env::vars();
    let _cwd = env::current_dir();
    let _tmp = env::temp_dir();
    let _home = env::home_dir();
    let _unix = env::is_unix();
    let _windows = env::is_windows();
    let _separator = env::OS_SEPARATOR;
}
