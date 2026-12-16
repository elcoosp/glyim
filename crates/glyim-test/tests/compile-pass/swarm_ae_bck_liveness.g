// COMPILER-BCK-LIVENESS: a borrow is live across a block boundary until its
// last use, so `pick` returning one of two references and the deref after the
// branch both type-check and lower through the object-emission pipeline.
//@ mode: compile-pass
//@ feature: COMPILER-BCK-LIVENESS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn pick<'a>(x: &'a i32, y: bool) -> &'a i32 { if y { x } else { x } }
fn main() -> i32 { let v = 42; let r = pick(&v, true); *r }
