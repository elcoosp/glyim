// `while let` over a local enum: the loop binds the payload of
// `E::A` each iteration and stops at the first non-matching variant.
// [E::A(20), E::A(22), E::B] sums 20 + 22 = 42 with i = 2.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-WHILE, LANG-MATCH-GUARDS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
enum E { A(i32), B }
fn main() -> i32 {
    let xs = [E::A(20), E::A(22), E::B];
    let mut i = 0;
    let mut sum = 0;
    while let E::A(v) = xs[i] {
        sum = sum + v;
        i = i + 1;
    }
    if sum != 42 { return 1; }
    if i != 2 { return 2; }
    42
}
