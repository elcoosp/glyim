// COMPILER-INCR-FINGERPRINT: compiling under an explicit opt level puts
// both the source and the build configuration into the SHA-256 fingerprint
// the query layer keys on (the same file at the default level is a
// different fingerprint).
//@ mode: compile-pass
//@ compile-flags: --opt-level=2
//@ feature: COMPILER-INCR-FINGERPRINT, TOOL-CLI-OPT-LEVEL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
const N: i32 = 42;
fn main() -> i32 { N }
