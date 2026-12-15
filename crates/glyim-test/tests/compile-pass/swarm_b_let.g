// Compile-pass rung (L1) for LANG-SYN-LET: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-SYN-LET, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let x: i32 = 20;
    let x = x + 1;
    let y = x + 21;
    y
}
