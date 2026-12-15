// Builtin `String::new()` WITHOUT `--with-stdlib`: the receiver ADT is
// zero-field (no storage), so `len()`/`is_empty()` must yield 0/true on
// both backends instead of extracting a nonexistent field. Regression
// for the LLVM ExtractOutOfRange in the len lowering arm.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    if String::new().len() == 0 && String::new().is_empty() { 42 } else { 1 }
}
