// GAP-0013 regression fixture (was the strict-xfail witness
// `run-pass/behavior/use_after_move_string_known_gap.g`): using a value
// after it was moved is a hard borrow error. Move analysis now checks
// terminator uses (the `len()` call's receiver) and keeps block summaries
// order-sensitive, so the moved-from read is diagnosed instead of
// silently reading copied storage in GAM / freed storage natively.
// (`String` from the stdlib was the original witness; a `Vec`-owning
// struct exercises the same move path without `--with-stdlib`.)
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Bag { items: Vec<i32> }
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    let _b = a;
    a.items.len() as i32 //~^^^ ERROR use of moved value
}
