// An `extern "C"` block declaring foreign functions (and nothing
// else) is accepted as a declaration; main does not call into it.
//@ mode: compile-pass
//@ feature: LANG-SYN-EXTERN-BLOCK, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" {
    fn glyim_abs(x: i32) -> i32;
}
fn main() -> i32 { 42 }
