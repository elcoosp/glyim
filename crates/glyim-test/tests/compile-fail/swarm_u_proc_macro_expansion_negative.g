// Compile-fail rung (L2) for COMPILER-PROC-MACRO-EXPANSION.
//
// Witness: a macro expansion whose transcriber references an unbound
// metavariable `$y` (no matcher fragment captures it). The expander must
// reject the expansion with a Comptime-category error (C0001) instead of
// silently dropping the token. The failed expansion leaves the call
// unexpanded, so name resolution also reports the macro name as unresolved
// (that secondary T0001 span lands at the macro item's end).
//
// NOTE: this is a DECLARATIVE-macro (`macro_rules!`) expansion error. It is
// the only honest expansion witness reachable here: a real proc-macro
// expansion failure requires building a proc-macro cdylib, which needs the
// LLVM backend, so such a fixture would be IGNORED in this probe. The
// expansion pipeline is shared, so this exercises the same C0001 rejection.
//@ mode: compile-fail
//@ expect-error-code: C0001
//@ feature: COMPILER-PROC-MACRO-EXPANSION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
macro_rules! m {
    ($x:expr) => { $y + $x };
} //~ ERROR unresolved name `m`
fn main() -> i32 {
    m!(1) //~ ERROR unbound metavariable `$y` in macro 'm' expansion
}
