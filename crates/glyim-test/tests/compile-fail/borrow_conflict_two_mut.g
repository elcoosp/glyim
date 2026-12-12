// CT-5 negative fixture for B0001 (borrow check error): two live `&mut`
// borrows of the same local. The second borrow conflicts with the first
// because the first reference is still used after it (NLL liveness).
// Regression for the loan-propagation fix: the loan must stay active
// when the reference is moved between locals and when the pointee is
// written through a `Deref` projection.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: COMPILER-BCK-NLL, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut x = 1;
    let a = &mut x;
    let b = &mut x; //~ ERROR cannot borrow
    *a = 3;
    *b = 4;
    *a
}
