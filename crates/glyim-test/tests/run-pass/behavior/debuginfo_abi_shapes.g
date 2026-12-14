// CODEGEN-LLVM-DEBUGINFO evidence: ABI shapes (struct by value, tuple
// return) whose debug locations the DWARF emitter records. The
// --debug-info flag's section output is pinned by the CLI test
// `test_emit_obj_debug_info_sections`. (20 + 22) + (20 + 22) - 42 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: CODEGEN-LLVM-DEBUGINFO, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Pair { a: i32, b: i32 }
fn make() -> Pair { Pair { a: 20, b: 22 } }
fn split() -> (i32, i32) { (20, 22) }
fn main() -> i32 {
    let p = make();
    let (x, y) = split();
    p.a + p.b + x + y - 42
}
