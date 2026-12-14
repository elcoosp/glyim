// `Box<T>` allocations run through the interpreter and exit cleanly.
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-BUILTIN-BOX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let b = Box::new(5);
    let c = Box::new(7);
    0
}
