// Negative for STD-CORE-STR: an unknown method on &str is rejected
// with T0001 (a diagnostic, not an ICE).
// `--with-stdlib` prepends the stdlib in the harness, shifting spans;
// the annotation therefore sits on the final line and the file has no
// trailing newline (cf. std_alloc_string_negative.g).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-STR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let s = "abc"; s.frobnicate_xyz() as i32 } //~ ERROR no method