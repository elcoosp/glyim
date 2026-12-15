// Compound assignment (`+=`, `-=`, `*=`) on a local and on a struct
// field: x goes 10 -> 15 -> 12 -> 24, s.n goes 10 -> 28; 24 + 28 = 52.
//@ mode: run-pass
//@ expect-exit: 52
//@ feature: LANG-SYN-COMPOUND-ASSIGN, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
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
