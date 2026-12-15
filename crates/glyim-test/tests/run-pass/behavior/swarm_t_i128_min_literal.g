// The most negative i128 is written as a negated literal whose
// magnitude (2^127) is one past i128::MAX: HIR folds negation into the
// literal, so it lowers to i128::MIN instead of panicking on Neg(Uint).
// Checks: MIN < 0, MIN + 1 > MIN, MIN == (MIN + 1) - 1, and same for i8.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-TY-PRIMITIVES, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let x: i128 = -170141183460469231731687303715884105728;
    if x >= 0 { return 1; }
    let y = x + 1;
    if y <= x { return 2; }
    if y - 1 != x { return 3; }
    let m: i8 = -128i8;
    if m + 1 - 1 != m { return 4; }
    42
}
