// Compile-fail rung (L2) for COMPILER-BCK-LIVENESS: `r` borrows `v` and is
// still live at `*r` after the assignment, so writing `v` while the borrow
// is live is rejected.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: COMPILER-BCK-LIVENESS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut v = 1;
    let r = &v;
    v = 2; //~ ERROR cannot assign to
    *r
}
