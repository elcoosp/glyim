// GAP-0014 regression fixture (was the strict-xfail witness
// `run-pass/behavior/double_consume_known_gap.g`): consuming the same
// owned value twice as a call argument is a hard borrow error.
// Signature-aware call-arg lowering emits `Move` for by-value `VarRef`
// arguments (and reborrows for `&`/`&mut` params), so the second
// `take(a)` is diagnosed instead of silently reading moved-from
// storage. A `Vec`-owning struct exercises the same move path as the
// original `String` witness without `--with-stdlib` line-shift issues.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Bag { items: Vec<i32> }
fn take(b: Bag) -> i32 { b.items.len() as i32 }
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    let _x = take(a);
    take(a) //~ ERROR use of moved value
}
