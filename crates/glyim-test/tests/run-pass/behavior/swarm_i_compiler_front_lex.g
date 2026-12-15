// Run-pass rung (L3, GAM) for COMPILER-FRONT-LEX: hex, binary and
// underscore-separated integer literals lex to their values.
// 0x10 (16) + 0b1010 (10) + 1_00 (100) = 126.
//@ mode: run-pass
//@ expect-exit: 126
//@ feature: COMPILER-FRONT-LEX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = 0x10;
    let b = 0b1010;
    let c = 1_00;
    a + b + c
}
