// Unit expression `()` as an irrefutable pattern and the never type
// coercing from `loop {}` in an if/else arm: the else branch diverges,
// so the taken branch's 42 types the whole expression.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-IF, LANG-SYN-RETURN, LANG-SYN-TUPLE-EXPR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn spin() -> i32 { loop {} }
fn main() -> i32 {
    let () = ();
    let n = 3;
    let v = if n > 0 { 42 } else { spin() };
    v
}
