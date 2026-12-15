// `let` bindings with a type ascription, an inferred type, and
// shadowing of an earlier binding: 20 -> 21 (shadow) -> 21 + 21 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-LET, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let x: i32 = 20;
    let x = x + 1;
    let y = x + 21;
    y
}
