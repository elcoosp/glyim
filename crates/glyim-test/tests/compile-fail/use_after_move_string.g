// GAP-0013 regression fixture (was the strict-xfail witness
// `run-pass/behavior/use_after_move_string_known_gap.g`): using a value
// after it was moved is a hard borrow error. `let _b = a` moves `a` in
// rvalue position — lowering now emits `Move(a)` there (it previously
// emitted `Copy`, masking the transfer from move analysis) — so the
// later `take(a)` is diagnosed instead of silently reading moved-from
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
    let _b = a;
    take(a) //~ ERROR use of moved value
}
