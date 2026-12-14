//@ mode: compile-pass
//@ feature: COMPILER-FRONT-DEFTABLE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Pt {
    v: i32,
}
fn get(p: Pt) -> i32 {
    p.v
}
fn main() -> i32 {
    let p = Pt { v: 7 };
    get(p)
}
