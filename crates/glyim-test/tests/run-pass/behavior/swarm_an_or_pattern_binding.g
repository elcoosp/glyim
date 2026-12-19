// Or-patterns in a match arm where every alternative binds the same
// name with `@`: `x @ 1 | x @ 2` matches 2 and binds x = 2, so 2 + 40 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-MATCH-GUARDS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let n = 2;
    match n { x @ 1 | x @ 2 => x + 40, _ => 0 }
}
