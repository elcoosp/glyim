// GAP-0004 regression fixture (was the strict-xfail witness
// `partial_move_drop_guard_known_gap.g`): a partial move out of a
// Drop-implementing parent must NOT suppress the parent destructor.
// Glyim-lower keeps the parent's drop flag set at field-move sites
// when the parent type has a user Drop impl (or is a generic param),
// so `Pair::drop` runs at block scope exit even though `p.a` was
// moved out; the counter reads 1 and the exit code is `1 + moved`.
// `p` is block-scoped so its destructor runs before the counter read
// (scope-end drops execute after the tail value is computed).
//@ mode: run-pass
//@ expect-exit: 2
//@ compile-flags: --with-stdlib
//@ feature: COMPILER-BCK-DROP-FLAGS, COMPILER-BCK-MOVE-ANALYSIS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
static mut DROPS: i32 = 0;

struct Item { v: i32 }
struct Pair { a: Item, b: Item }

impl Drop for Pair {
    fn drop(&mut self) { unsafe { DROPS = DROPS + 1; } }
}

fn take(it: Item) -> i32 { it.v }

fn main() -> i32 {
    let moved = {
        let p = Pair { a: Item { v: 1 }, b: Item { v: 2 } };
        take(p.a)
    };
    unsafe { DROPS + moved }
}
