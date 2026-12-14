// Negative for COMPILER-LAYOUT-SIZE-ALIGN: the `size_of` result
// (a layout query) is used where a `bool` is required — a T0001
// mismatched-types error. This fixture needs `--with-stdlib` for
// `mem::size_of`; the harness prepends the stdlib, shifting spans,
// so the diagnostic line clamps to the final line — the annotation
// therefore sits on the last line and the file has no trailing
// newline (cf. the line-shift note in `use_after_move_string.g`).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-LAYOUT-SIZE-ALIGN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
//@ compile-flags: --with-stdlib
fn main() -> bool { mem::size_of::<i32>() as i32 } //~ ERROR mismatched types