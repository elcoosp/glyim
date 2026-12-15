// Compile-pass rung (L1) for LANG-SYN-COMPOUND-ASSIGN: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-SYN-COMPOUND-ASSIGN, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct S { n: i32 }
fn main() -> i32 {
    let mut x: i32 = 10;
    x += 5;
    x -= 3;
    x *= 2;
    let mut s = S { n: 10 };
    s.n += 18;
    x + s.n
}
