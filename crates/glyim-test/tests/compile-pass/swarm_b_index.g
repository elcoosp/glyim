// Compile-pass rung (L1) for LANG-SYN-INDEX: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-SYN-INDEX, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = [3, 9, 27];
    let i = 1usize;
    let n = [[1, 2], [30, 12]];
    a[i] + n[1][1]
}
