// Range-slicing a Vec goes through Deref to its slice: `&v[..]` and
// `&v[1..]` must read the Vec's length word (not a capacity or raw
// header) and agree with the slice data. Returns 42 only if both
// lengths are right.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-ALLOC-VEC, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let v = Vec::new();
    v.push(10);
    v.push(20);
    v.push(30);
    let all = &v[..];
    if all.len() != 3 { return 1; }
    let tail = &v[1..];
    if tail.len() != 2 { return 2; }
    42
}
