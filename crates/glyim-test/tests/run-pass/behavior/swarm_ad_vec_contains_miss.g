// Slice `contains` hit/miss polarities on the LLVM backend, for the
// receivers whose fat pointer is built at the call boundary:
// `Vec<T>` (deref and `as_slice`), an explicit `&a[..]` receiver, and a
// `&&[T; N]` reborrow. The last one is the regression this fixture was
// added for: the array fattening arm used the address of the pointer
// slot as the slice data pointer, so every element read was a stack
// word (a hit was reported as a miss).
//
// GAM is not declared: indexing a let-bound fat slice (`let s = &a[..]`
// then `s.contains(..)`) is a pre-existing interpreter limitation, so
// the hit polarity cannot be asserted there. `Vec` and the miss
// polarity are covered on GAM by swarm_q_vec_contains.g.
//
// `contains`/`Vec` come from the stdlib, so this fixture needs
// `--with-stdlib`.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-VEC, TOOL-TEST-RUN-PASS
//@ backends: llvm
//@ needs-llvm
fn main() -> i32 {
    let mut v = Vec::new();
    v.push(10);
    v.push(20);
    v.push(30);
    if !v.contains(&20) { return 1; }
    if v.contains(&99) { return 2; }
    if !v.as_slice().contains(&10) { return 3; }
    if v.as_slice().contains(&99) { return 4; }

    let a = [10, 20, 30];
    let s = &a[..];
    if !s.contains(&20) { return 5; }
    if s.contains(&99) { return 6; }

    let r = &a;
    let rr = &r;
    if !rr.contains(&20) { return 7; }
    if rr.contains(&99) { return 8; }

    42
}
