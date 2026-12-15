// Run-pass rung (L3, GAM) for LANG-SYN-IF-LET: `if let` over a local
// enum takes the binding arm for Some (31) and the else arm for None
// (11): 31 + 11 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-IF-LET, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
enum E { Some(i32), None }
fn main() -> i32 {
    let a: i32 = if let E::Some(x) = E::Some(31) { x } else { 0 };
    let b: i32 = if let E::Some(_) = E::None { 1 } else { 11 };
    a + b
}
