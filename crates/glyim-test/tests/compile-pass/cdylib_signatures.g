// CODEGEN-LLVM-CDYLIB positive fixture (L1 evidence): library-shaped
// programs (exports without an entry main, extern declarations,
// composite signatures) compile through the cdylib emission pipeline
// stages.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: CODEGEN-LLVM-CDYLIB, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" { fn glyim_panic(msg: *const u8, len: usize) -> !; }
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn split() -> (i32, i32) { (1, 2) }
fn main() {}
