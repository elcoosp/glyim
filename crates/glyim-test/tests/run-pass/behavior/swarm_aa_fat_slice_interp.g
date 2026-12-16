//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: LANG-TY-SLICE, STD-CORE-SLICE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
//
// Fat-slice support in the MIR interpreter. Two shapes that used to panic
// with "deref projection on non-reference value":
//
//   * `sum(&[10, 20, 12])` passes a thin `&[i32; 3]` into a `&[i32]`
//     parameter (LLVM unsizes it at the call boundary; the interpreter now
//     models that as a `Slice`), and the recursive `[x, ..rest]` pattern
//     rebuilds `rest` as a `{ptr, len}` aggregate.
//   * `&a[..]` materialises a `{ptr, len}` aggregate directly, and `sl[1]`
//     indexes through its data pointer.
fn sum(s: &[i32]) -> i32 {
    match s {
        [] => 0,
        [x, ..rest] => x + sum(rest),
    }
}

fn main() -> i32 {
    let a = [10, 20, 12];
    let sl = &a[..];
    let total = sum(&[10, 20, 12]);
    if sl[1] == 20 { total } else { 0 }
}
