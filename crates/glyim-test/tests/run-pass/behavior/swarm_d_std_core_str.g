// STD-CORE-STR: core &str methods (starts_with/ends_with/contains/len/
// as_bytes/is_empty) resolve and behave under the assembled stdlib.
//@ mode: run-pass
//@ expect-exit: 0
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-STR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let s = "hello";
    if !s.starts_with("he") { return 1; }
    if !s.ends_with("lo") { return 2; }
    if !s.contains("ell") { return 3; }
    if s.len() != 5 { return 4; }
    let b = s.as_bytes();
    if b.len() != 5 { return 5; }
    if s.is_empty() { return 6; }
    0
}
