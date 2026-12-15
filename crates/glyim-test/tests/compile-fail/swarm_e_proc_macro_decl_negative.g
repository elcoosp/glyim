// Compile-fail rung (L2) for LANG-MACRO-PROC-DECL: `mk!(x)` without the
// `--proc-macro-deps` flag is an unresolved name (T0001).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-MACRO-PROC-DECL, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { mk!(x) } //~ ERROR unresolved name `mk`
    //~| ERROR unresolved name `x`
