// Irrefutable tuple/struct `let` patterns, a `mut` binding pattern, and
// arm-local shadowing: P { x: 2, y: 3 } -> (mut a, b) = (2, 3) with
// a = 39; the guard arm rebinds n = 5 and yields 0. 39 + 3 + 0 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-LET, LANG-SYN-MUT, LANG-SCOPE-SHADOWING, LANG-MATCH-GUARDS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P { x: i32, y: i32 }
fn main() -> i32 {
    let p = P { x: 2, y: 3 };
    let P { x, y } = p;
    let (mut a, b) = (x, y);
    a = a + 37;
    let n = 5;
    let m = match n { n if n > 3 => n - 5, n => n };
    a + b + m
}
