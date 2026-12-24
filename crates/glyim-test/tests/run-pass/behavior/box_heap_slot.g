// `Box::new` allocates a distinct heap slot per call. Writing through one
// box must not change another box holding the same value.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-BUILTIN-BOX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut a = Box::new(40);
    let b = Box::new(40);
    *a = *a + 2;
    *a + (*b - 40)
}
