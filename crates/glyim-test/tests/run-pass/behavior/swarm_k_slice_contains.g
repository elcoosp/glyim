// Array `[T; N]` slice methods: `contains` must find a present element
// and miss an absent one, and `is_empty` must reflect the actual length
// in both polarities (non-empty `[10, 20, 30]`, empty `[i32; 0]`).
// Returns 42 only if every check passes.
//
// `contains` is defined by the stdlib `impl<T> [T]` in slice.g, so this
// fixture needs `--with-stdlib` (without it, typeck reports
// "no method `contains` found for type").
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-SLICE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = [10, 20, 30];
    let e: [i32; 0] = [];
    if !a.contains(&20) { return 1; }
    if a.contains(&99) { return 1; }
    if a.is_empty() { return 1; }
    if !e.is_empty() { return 1; }
    42
}
