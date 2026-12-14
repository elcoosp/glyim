// CODEGEN-LLVM-CROSS-AARCH64 evidence: ABI shapes (struct by value,
// tuple return) lowered for a foreign triple — cross object emission
// is pinned by `test_emit_obj_cross_aarch64_linux` (ELF e_machine
// 183). (20 + 22) + (20 + 22) - 42 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: CODEGEN-LLVM-CROSS-AARCH64, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Pair { a: i32, b: i32 }
fn make() -> Pair { Pair { a: 20, b: 22 } }
fn split() -> (i32, i32) { (20, 22) }
fn main() -> i32 {
    let p = make();
    let (x, y) = split();
    p.a + p.b + x + y - 42
}
