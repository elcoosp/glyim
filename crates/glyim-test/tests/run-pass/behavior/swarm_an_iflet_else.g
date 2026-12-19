// `if let ... else` over a local enum, taken and not taken:
// E::A(40) binds v = 40, E::B falls into the else arm with 2 -> 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-IF-LET, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
enum E { A(i32), B }
fn main() -> i32 {
    let x = E::A(40);
    let y = E::B;
    let a = if let E::A(v) = x { v } else { 0 };
    let b = if let E::A(v) = y { v } else { 2 };
    a + b
}
