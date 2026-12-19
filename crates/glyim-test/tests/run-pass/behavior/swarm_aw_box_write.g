// Writing through a Box: Box<T>'s builtin representation is the inline T
// in a one-field aggregate, so `*b` as a place is `b.0` (Field(0), not
// Deref). 40 + 2 = 42 read back through the box.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-BUILTIN-BOX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut b = Box::new(40);
    *b = *b + 2;
    *b
}
