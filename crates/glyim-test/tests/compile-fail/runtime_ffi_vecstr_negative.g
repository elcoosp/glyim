// Negative for RUNTIME-FFI-VECSTR: `String::from_utf8` yields a
// Result, not a bool. `--with-stdlib` prepends the stdlib in the
// harness, shifting spans; the annotation therefore sits on the final
// line and the file has no trailing newline (cf.
// compiler_layout_size_align_negative.g).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: RUNTIME-FFI-VECSTR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> bool { let mut v = Vec::new(); v.push(104u8); String::from_utf8(v) } //~ ERROR mismatched types