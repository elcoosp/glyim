// CODEGEN-LLVM-OBJ evidence: a struct passed by value (16-byte
// composite) through the LLVM ABI lowering — the object emission path
// the native backend links from. Exit 42 = 20 + 22.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: CODEGEN-LLVM-OBJ, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn main() -> i32 { add(Pair { a: 20, b: 22 }) }
