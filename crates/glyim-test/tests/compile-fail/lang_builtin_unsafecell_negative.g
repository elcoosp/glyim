// Negative for LANG-BUILTIN-UNSAFECELL: `UnsafeCell::get` yields a raw
// pointer to the cell contents, not a bool. `--with-stdlib` prepends
// the stdlib in the harness, shifting spans; the annotation therefore
// sits on the final line and the file has no trailing newline (cf.
// compiler_layout_size_align_negative.g).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-UNSAFECELL, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> bool { let c = UnsafeCell::new(9); c.get() } //~ ERROR mismatched types