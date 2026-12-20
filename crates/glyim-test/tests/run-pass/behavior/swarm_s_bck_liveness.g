// Cross-block liveness: each region below is live across a control-flow
// join, so the borrow checker must merge liveness at the join rather than
// treating each block in isolation.
//
//  (1) `pick` keeps `a` borrowed on the else path while the then path
//      overwrites it with `&b`; the reference is read after the `if`.
//  (2) `total` is live across every iteration of the `while` loop.
//  (3) `r2` is a reborrow of `r`: `r` is dead while `r2` lives, live again
//      after the block, then reborrowed again at the call to `bump`.
//  (4) `bb` is moved on the then arm and only borrowed on the else arm;
//      the join must mark it dead afterwards so the move is not a conflict.
//
// Every intermediate value is folded into `n`, so a liveness mistake that
// silently drops a live region changes the exit code.
//@ mode: run-pass
//@ expect-exit: 69
//@ feature: COMPILER-BCK-LIVENESS, TOOL-TEST-RUN-PASS
//@ backends: gam

struct Box2 { v: i32 }

fn take(b: Box2) -> i32 { b.v }
fn peek(b: &Box2) -> i32 { b.v }
fn bump(r: &mut i32) { *r = *r + 1; }

fn main() -> i32 {
    // (1) Borrow live across a branch join, used after a conditional
    // reassignment of the reference.
    let a = 10;
    let b = 20;
    let mut pick: &i32 = &a;
    let mut n = 0;
    if a < b {
        pick = &b;
        n = n + 1;
    } else {
        n = n + 100;
    }
    n = n + *pick;                    // 1 + 20 = 21

    // (2) Accumulator live across every loop iteration.
    let mut i = 0;
    let mut total = 0;
    while i < 4 {
        total = total + i;
        i = i + 1;
    }
    n = n + total;                    // 21 + 6 = 27

    // (3) Reborrow: the child borrow dies at the block end, the parent is
    // live again, and `bump` reborrows it a second time.
    let mut x = 5;
    {
        let r = &mut x;
        let r2 = &mut *r;
        *r2 = *r2 + 10;               // x = 15
    }
    let r3 = &mut x;
    bump(&mut *r3);                   // x = 16
    *r3 = *r3 + 1;                    // x = 17
    n = n + x;                        // 27 + 17 = 44

    // (4) Move on one arm, borrow on the other; dead after the join.
    let bb = Box2 { v: 25 };
    if n > 0 {
        n = n + take(bb);
    } else {
        n = n + peek(&bb);
    }

    n                                 // 44 + 25 = 69
}
