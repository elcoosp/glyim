// Compile-pass rung (L1) for STD-CORE-STR: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-STR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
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
