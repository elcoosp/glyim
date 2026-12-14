// CODEGEN-LLVM-ASM evidence: ABI shapes (struct by value, tuple
// return) through the LLVM lowering the assembly emitter prints.
// Assemble+link+run round-trip is pinned by the CLI test
// `test_emit_asm_round_trip`. (20 + 22) + (20 + 22) - 42 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: CODEGEN-LLVM-ASM, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Pair { a: i32, b: i32 }
fn make() -> Pair { Pair { a: 20, b: 22 } }
fn split() -> (i32, i32) { (20, 22) }
fn main() -> i32 {
    let p = make();
    let (x, y) = split();
    p.a + p.b + x + y - 42
}
