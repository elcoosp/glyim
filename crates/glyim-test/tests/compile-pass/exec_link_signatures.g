// CODEGEN-LLVM-EXEC positive fixture (L1 evidence): runtime-linked
// shapes (extern declarations, String/Vec growth, panic path) compile
// through the object+link pipeline stages.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: CODEGEN-LLVM-EXEC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
extern "C" { fn glyim_panic(msg: *const u8, len: usize) -> !; }
fn grow() -> i32 {
    let mut s = String::new();
    let mut i = 0;
    while i < 50 { s.push_str("a"); i = i + 1; }
    s.len() as i32
}
fn main() {}
