// Primitive associated constants carry their real values, not a
// placeholder 0: `i32::MAX`, `i32::MIN`, `u8::MAX`, `usize::MAX`,
// `i64::MIN`, `u128::MAX`, `i128::MIN`, `i8::MIN`, `u64::MAX`.
// Each check returns its own code on failure; 42 means all passed.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-TY-PRIMITIVES, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    if i32::MAX != 2147483647 { return 1; }
    if i32::MIN != -2147483648 { return 2; }
    if i32::MIN + 1 != -2147483647 { return 3; }
    if u8::MAX != 255 { return 4; }
    if usize::MAX == 0 { return 5; }
    if i64::MIN >= 0 { return 6; }
    if u128::MAX == 0 { return 7; }
    if i128::MIN >= 0 { return 8; }
    if i8::MIN != -128 { return 9; }
    if u64::MAX == 0 { return 10; }
    if usize::MAX as i64 as i32 != -1 { return 11; }
    42
}
