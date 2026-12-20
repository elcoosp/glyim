// Dead-code shapes the MIR DCE pass must see through:
//   * an unused `let` binding (a dead store that is never read),
//   * a branch guarded by `if false` whose body computes values,
//   * a value read only inside that unreachable branch,
//   * a `while false` loop whose body can never run,
//   * a binding shadowed before its first value is read,
//   * a tail value that is only reachable after an early `return`.
// The program still contains one genuine type error on a live path.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-OPT-DCE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn early_return(x: i32) -> i32 {
    let tail = x + 1;
    return x;
    tail
}
fn main() -> i32 {
    let never_read = 41;
    let mut dead = 0;
    if false {
        dead = dead + 1;
        let only_here = dead * 2;
        dead = only_here;
    }
    while false {
        dead = dead + 100;
    }
    let overwritten = 1;
    let overwritten = 2;
    let mut counter = 0;
    loop {
        counter = counter + 1;
        if counter > 2 {
            break;
        }
    }
    let bad: bool = counter; //~ ERROR mismatched types
    if bad { overwritten } else { dead }
}
