// Strict-xfail witness for GAP-0014 (found 2026-12-13 while closing
// GAP-0013): consuming the same owned value twice as a call argument
// compiles without any diagnostic. `take(a)` lowers its argument in
// operand position, where `VarRef` reads keep the historic `Copy`
// (method autoref receivers arrive in the same operand shape and must
// reborrow, not move — see `lower_expr_to_operand`), so move analysis
// never records the transfer and the second `take(a)` silently reads
// the moved-from storage. Rvalue-position moves (`let _b = a`) are
// diagnosed (GAP-0013); operand-position moves are the remaining hole.
//
// While GAP-0014 is open this fixture pins the silent outcome (exit 0);
// when operand-position moves are recorded it becomes a compile error
// and this fixture FAILS with `known-gap GAP-0014 closed` (strict
// xfail) — retire it and migrate to a compile-fail fixture then.
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam
//@ known-gap: GAP-0014
struct Bag { items: Vec<i32> }
fn take(b: Bag) -> i32 { b.items.len() as i32 }
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    let _x = take(a);
    take(a)
}
