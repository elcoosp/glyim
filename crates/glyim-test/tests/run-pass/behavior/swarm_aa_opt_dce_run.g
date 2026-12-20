// MIR dead-code elimination: a program dense in dead shapes that must
// still run and produce a deterministic exit code. Every dead value is
// chosen so that a broken DCE (one that keeps the dead work alive, or
// worse, drops live work) changes the result distinctly:
//   * unused `let`s (never read)
//   * values only read inside a constant-false branch
//   * shadowed bindings where the earlier ones are only used to build
//     the next one
//   * a dead tail after an early `return`
//   * a `while` loop whose counter-carried value is live
// main must exit 42; if any dead branch leaked it would exit 109.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-OPT-DCE, TOOL-TEST-RUN-PASS
//@ backends: gam

fn classify(n: i32) -> i32 {
    let unused_before = n * 3;         // never read
    if n > 100 {
        return 1;
        let dead_after_return = n + 7; // dead tail after early return
        return dead_after_return;
    }
    let mut total = 0;
    if false {
        // constant-false branch: `phantom` is only used here
        let phantom = n + 1000;
        total = total + phantom;
    }
    let mut i = 0;
    while i < n {
        let step = 1;
        total = total + step;
        i = i + 1;
    }
    total
}

fn tail(n: i32) -> i32 {
    let x = n + 1;
    if x > 0 {
        return x * 2;
        let never = x + 100;          // unreachable tail
        return never;
    }
    0
}

fn main() -> i32 {
    let never_used = 99;              // read only inside the dead branch below
    let shadowed = 1;
    let shadowed = shadowed + 10;      // earlier binding only feeds the next
    let shadowed = shadowed + 31;      // 1 + 10 + 31 = 42
    let dead_store = 7;
    let dead_store = 8;               // first store is dead
    let dead_only = 5;
    if false {
        let also_dead = dead_only * 2 + never_used; // 10 + 99 = 109
        return also_dead;             // would exit 109 if this branch ran
    }
    // classify: 0 -> 0, 50 -> 50, 200 -> 1 (early return path)
    let v = classify(50) - 50 + classify(200) - 1 + classify(0);
    // tail(1) -> (1 + 1) * 2 = 4; the unreachable tail would give 102
    let t = tail(1) - 4;
    shadowed + v + t
}
