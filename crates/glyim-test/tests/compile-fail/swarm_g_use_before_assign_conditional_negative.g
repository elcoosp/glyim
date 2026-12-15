// GAP-0019: assigning only inside one branch does not initialize the
// deferred let for the read after the join.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-SYN-LET, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut x: i32;
    if true { x = 1; }
    x //~ ERROR uninitialized
}
