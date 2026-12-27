// HRTB negative witness: `for<'a>` accepts the binder, so the bound's
// body is type-checked. The lifetime `'b` in the return type is not bound
// by the `for<'a>` binder (nor by any enclosing lifetime parameter), so
// the higher-ranked bound is ill-formed and rejected with a real T0001
// diagnostic instead of the old parse error.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ expect-error: is not bound by any enclosing `for<...>` binder
//@ feature: COMPILER-SOLVE-HRTB, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn bad<F>(f: F) where F: for<'a> Fn(&'a i32) -> &'b i32 { //~ ERROR is not bound by any enclosing
    let _ = f;
}
fn main() {}
