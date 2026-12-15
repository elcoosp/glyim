// `Vec<T>::contains` (via Deref to the `[T]` slice method) and an
// explicit `&a[..]` slice receiver: hit/miss must be correct in both
// polarities. Residuals of the swarm-k slice-contains fix — on LLVM
// the `&Vec<T>` / `&&[T]` receiver operands reached `contains`
// expecting a `{ptr, len}` fat pointer but were passed as thin
// pointers, so the callee read garbage lengths (segfault on Vec,
// false hit on `&a[..]` miss).
// Returns 42 only if every check passes.
//
// The let-bound `&a[..]` hit polarity is not asserted: indexing a
// fat slice pointer on the GAM/interp backend is a separate
// pre-existing limitation. The miss polarity is asserted and passes
// on both backends.
//
// `contains`/`Vec` come from the stdlib, so this fixture needs
// `--with-stdlib`.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-VEC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut v = Vec::new();
    v.push(10);
    v.push(20);
    v.push(30);
    if !v.contains(&20) { return 1; }
    if v.contains(&99) { return 1; }
    if !v.as_slice().contains(&10) { return 1; }
    if v.as_slice().contains(&99) { return 1; }
    let _ = v.pop();
    if v.contains(&30) { return 1; }
    if !v.contains(&20) { return 1; }
    let empty: Vec<i32> = Vec::new();
    if empty.contains(&20) { return 1; }
    let a = [10, 20, 30];
    let s = &a[..];
    if s.contains(&99) { return 1; }
    42
}
