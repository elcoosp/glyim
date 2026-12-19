// Compile-fail rung (L2) for COMPILER-BCK-DROP-FLAGS / COMPILER-OPT-DROP-ELAB:
// a `Drop`-implementing binding that was moved out cannot be used again, so
// drop-flag elaboration never treats the moved-out local as initialized and
// never schedules a second drop.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: COMPILER-BCK-DROP-FLAGS, COMPILER-OPT-DROP-ELAB, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Guard { n: i32 }
impl Drop for Guard { fn drop(&mut self) {} }
fn main() -> i32 {
    let g = Guard { n: 1 };
    let h = g;
    let i = g; //~ ERROR use of moved value
    h.n + i.n
}
