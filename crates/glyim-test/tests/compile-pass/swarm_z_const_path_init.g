// A const initializer may refer to an earlier constant by name: the const
// evaluator is seeded with the values already produced in the module, so
// `INTEREST_BOTH` folds instead of failing with
// "path expressions not yet supported in const eval for non-local paths".
//@ mode: compile-pass
//@ feature: COMPILER-INTERP-CONST-EVAL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
const INTEREST_READ: u32 = 1;
const INTEREST_WRITE: u32 = 2;
const INTEREST_BOTH: u32 = INTEREST_READ | INTEREST_WRITE;

fn main() -> i32 {
    INTEREST_BOTH as i32
}
