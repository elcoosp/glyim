// Negative for STD-ALLOC-STRING: an owned String is not a bool.
// `--with-stdlib` prepends the stdlib in the harness, shifting spans;
// the annotation therefore sits on the final line and the file has no
// trailing newline (cf. compiler_layout_size_align_negative.g).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-STRING, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> bool { String::new() } //~ ERROR mismatched types