// Compile-pass rung (L1) for COMPILER-SOLVE-FULFILLMENT: three call sites
// queue obligations (`Copy + Default`, a where-clause pair, and `Send`)
// that the trait solver's fulfillment context discharges during checking.
//@ mode: compile-pass
//@ feature: COMPILER-SOLVE-FULFILLMENT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn pick<T: Copy + Default>(x: T) -> T { x }
fn pair<A, B>(a: A, b: B) -> (A, B) where A: Copy, B: Copy { (a, b) }
fn needs_send<T: Send>(x: T) -> T { x }
fn main() -> i32 {
    let n: i32 = pick(42);
    let (a, b) = pair(1, 2);
    let s = needs_send(7);
    n + a + b + s - 10
}
