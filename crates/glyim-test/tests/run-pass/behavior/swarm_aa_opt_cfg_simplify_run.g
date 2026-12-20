// COMPILER-OPT-CFG-SIMPLIFY runtime fixture: every branch shape the MIR
// CFG simplifier must fold or rewire is exercised here, and the exit code
// depends on which edges actually execute.
//
//   - a counting loop with both `break` and `continue`
//   - constant conditions (`if true`, `if false`) whose dead arm is never taken
//   - nested if/else with empty blocks in both the inner and outer arms
//   - a standalone empty block
//   - if-let on a local enum, taken and not taken
//   - an early `return` in a branch that is not taken
//   - a helper whose early returns classify the argument
//
// Every arm carries a distinct weight, so a wrong edge (falling into a dead
// arm, skipping a live one, mis-merging a block) changes the total.
// acc: 13 (loop) + 1 + 2 (const conds) + 4 (nested) + 5 + 3 (if-let)
//      + 1 + 10 + 3 (classify) = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-OPT-CFG-SIMPLIFY, TOOL-TEST-RUN-PASS
//@ backends: gam
enum E { A(i32), B }

fn classify(n: i32) -> i32 {
    if n < 0 {
        return 1;
    }
    if n == 0 {
        return 10;
    }
    n
}

fn main() -> i32 {
    let mut acc = 0;
    let mut i = 0;
    loop {
        i = i + 1;
        if i > 5 {
            break;
        }
        if i == 2 {
            continue;
        }
        acc = acc + i;
    }
    // 1 + 3 + 4 + 5 = 13

    if true {
        acc = acc + 1;
    } else {
        acc = acc + 100;
    }
    if false {
        acc = acc + 100;
    } else {
        acc = acc + 2;
    }
    // 16

    if acc > 10 {
        if acc > 20 {
            { }
        } else {
            acc = acc + 4;
        }
    } else {
        { }
    }
    // 20

    { }

    let a = E::A(5);
    let b = E::B;
    if let E::A(v) = a {
        acc = acc + v;
    } else {
        acc = acc + 100;
    }
    if let E::A(v) = b {
        acc = acc + 100;
    } else {
        acc = acc + 3;
    }
    // 28

    if acc > 1000 {
        return 99;
    }

    acc = acc + classify(-7) + classify(0) + classify(3);
    acc
}
