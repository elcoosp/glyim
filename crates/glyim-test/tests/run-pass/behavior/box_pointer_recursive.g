// `Box<T>` is a heap pointer, so a recursive struct behind
// `Option<Box<N>>` has a finite size. Constructing and dereferencing the
// recursive type must work on both backends.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-BUILTIN-BOX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct N {
    value: i32,
    next: Option<Box<N>>,
}
fn main() -> i32 {
    let tail = Box::new(N {
        value: 40,
        next: Option::None,
    });
    let head = Box::new(N {
        value: 2,
        next: Option::Some(tail),
    });
    let n: N = *head;
    n.value + 40
}
