// Compile-pass rung (L1) for STD-STD-PROCESS: with --with-stdlib the
// `process` module is assembled, so `process::id`/`parent_id`/`abort`
// and the `Command`/`Stdio` types resolve and type-check.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-PROCESS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn abort_now() -> i32 {
    process::abort()
}

fn main() -> i32 {
    let cmd = Command::new("echo");
    let _ = cmd.arg("hello");
    let _stdio = Stdio::Piped;
    let _ppid = process::parent_id();
    if process::id() == 0 {
        abort_now()
    } else {
        0
    }
}
