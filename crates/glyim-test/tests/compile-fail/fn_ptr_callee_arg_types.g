// A fn-pointer callee has a fully known signature, so a provably wrong
// argument type is diagnosed just like a function-item call — arity is
// not the only check.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-FN-PTR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn inc(x: i32) -> i32 { x + 1 }
fn main() -> i32 {
    let f: fn(i32) -> i32 = inc;
    f(true) //~ ERROR mismatched types
}
