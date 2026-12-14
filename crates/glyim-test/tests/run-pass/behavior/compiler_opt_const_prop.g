// COMPILER-OPT-CONST-PROP runtime fixture: the constant `6 * 7`
// folds to 42 at compile time and the program exits with it.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-OPT-CONST-PROP, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
const X: i32 = 6 * 7;
fn main() -> i32 { X }
