//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TY-FN-PTR, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn inc(x: i32) -> i32 { x + 1 }
fn apply(f: fn(i32) -> i32, v: i32) -> i32 { f(v) }
fn main() -> i32 {
    apply(5, 52) //~ ERROR mismatched types
}
