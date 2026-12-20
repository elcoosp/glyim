// Compile-fail rung (L2) for STD-ALLOC-RC: `Rc` exposes only `new`,
// `strong_count`, `Clone`, `Deref` and `Drop` - there is no `weak_count`.
// With --with-stdlib the diagnostic is reported at fixture EOF, so the
// annotation sits on the final line (no trailing newline).
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-ALLOC-RC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
//@ timeout: 180
fn main() -> i32 {
    let rc: Rc<i32> = Rc::new(21);
    let n = rc.weak_count();
    if n == 0 { 0 } else { 1 }
} //~ ERROR no method