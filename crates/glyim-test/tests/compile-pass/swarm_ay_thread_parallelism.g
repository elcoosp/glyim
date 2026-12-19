// Resolution rung for the assembled thread module: `available_parallelism`
// type-checks and returns `Result<usize>`. It is a runtime FFI shape, so this
// fixture only pins the resolution level, not a run.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-THREAD, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let r = thread::available_parallelism();
    match r { Result::Ok(_) => 42, Result::Err(_) => 0 }
}
