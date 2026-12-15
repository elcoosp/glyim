// Slice-pattern rest: `..rest` binds the remaining array, `..` ignores the
// middle. [10,20,30,40]: x=10, rest=[20,30,40] (len 3, rest[0]=20);
// [first, .., last] on [10,20,30]: first=10, last=30; [..] matches any
// length. All checks pass -> 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-MATCH-GUARDS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = [10, 20, 30, 40];
    let [x, ..rest] = a;
    if x != 10 { return 1; }
    if rest.len() != 3 { return 2; }
    if rest[0] != 20 { return 3; }
    let b = [10, 20, 30];
    let [first, .., last] = b;
    if first != 10 { return 4; }
    if last != 30 { return 5; }
    let [..] = b;
    let c = [7, 8];
    let d = match c {
        [..all] => all.len() as i32,
        _ => 0,
    };
    if d != 2 { return 6; }
    42
}
