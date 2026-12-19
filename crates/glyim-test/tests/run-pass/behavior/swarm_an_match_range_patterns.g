// Inclusive range patterns in `match`: an integer range (`1..=3`) and a
// char range (`'a'..='z'`) each select their arm: 20 + 22 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-MATCH-GUARDS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let n = 3;
    let a = match n { 1..=3 => 20, _ => 0 };
    let c = 'm';
    let b = match c { 'a'..='z' => 22, _ => 0 };
    a + b
}
