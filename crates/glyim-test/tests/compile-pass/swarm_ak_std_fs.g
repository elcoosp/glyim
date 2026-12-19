// Compile-pass rung for STD-STD-FS: with --with-stdlib the `fs` module is
// assembled into the minimal stdlib, so its types and free functions resolve
// and type-check (the runtime FFI hooks are exercised by the native corpus).
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-FS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let path = "/tmp/glyim_swarm_ak_std_fs_probe";
    let _ = fs::write(path, "hello".as_bytes());
    let ok = fs::exists(path);
    let _ = fs::create_dir_all(path);
    let opts = fs::OpenOptions::new().read(true).write(true);
    let _ = opts.open(path);
    match fs::read_to_string(path) {
        Result::Ok(s) => if s == "hello" { 42 } else { 1 },
        Result::Err(_) => if ok { 2 } else { 3 },
    }
}
