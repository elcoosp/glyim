// Run-pass rung (L3) for COMPILER-FRONT-PARSE: a program mixing
// while/compound-assign, match-as-expression and if-let parses and
// runs to 42 (10 + 20 + 4 + 4 + 4).
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-FRONT-PARSE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut s = 0;
    let mut i = 0;
    while i < 5 { i += 1; s += match i { 1 => 10, 2 => 20, _ => 4 } }
    if let Option::Some(v) = Option::Some(s) { v } else { 1 }
}
