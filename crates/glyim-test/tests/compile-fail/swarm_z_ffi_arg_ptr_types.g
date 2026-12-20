// A ground scalar argument to a raw-pointer parameter of an extern fn is a
// provable type mismatch: an integer or string is not a pointer, and the
// only intended pointer coercion (`&T -> *const T`) stays allowed.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-EXTERN-BLOCK, COMPILER-TI-UNIFICATION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn glyim_fs_open(path: *const u8, len: usize, flags: u32) -> i32;
}

fn main() -> i32 {
    glyim_fs_open(7i32, 3, 0u32); //~ ERROR mismatched types
    glyim_fs_open("str", 3usize, 0u32); //~ ERROR mismatched types
    0
}
