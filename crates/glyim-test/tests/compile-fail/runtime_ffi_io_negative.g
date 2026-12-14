//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-IO, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" { fn glyim_stdout_write(fd: i32, buf: *const u8, len: usize) -> isize; }
fn main() -> i32 {
    unsafe { glyim_stdout_write(1, 42, 2) as i32 } //~ ERROR mismatched types
}
