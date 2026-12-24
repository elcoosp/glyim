// A `String` ADT value is not a pointer, even though its name looks
// like the primitive str spelling: passing it to a `*const u8` extern
// parameter is a provable type mismatch.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ timeout: 180
//@ feature: LANG-SYN-EXTERN-BLOCK, STD-ALLOC-STRING, COMPILER-TI-UNIFICATION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" { fn takes_bytes(p: *const u8) -> i32; }
fn main() -> i32 { takes_bytes(String::new()) } //~ ERROR mismatched types