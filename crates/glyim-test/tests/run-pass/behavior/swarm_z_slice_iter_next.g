// `iter().next()` on a range-sliced slice must yield the first element: the
// fat slice `{data_ptr, len}` is a pointer+length header, not a two-element
// list, so the interpreter's `iter` builtin has to read through the data
// pointer instead of turning the header into characters.
//@ mode: run-pass
//@ expect-exit: 20
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-VEC, STD-CORE-ITER, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let a = [10, 20, 30];
    let s: &[i32] = &a[1..3];
    *s.iter().next().unwrap()
}
