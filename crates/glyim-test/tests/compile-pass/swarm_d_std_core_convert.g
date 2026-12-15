// Compile-pass rung (L1) for STD-CORE-CONVERT: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CONVERT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let s = 42.to_string();
    if s.as_str().len() == 2 { 0 } else { 1 }
}
