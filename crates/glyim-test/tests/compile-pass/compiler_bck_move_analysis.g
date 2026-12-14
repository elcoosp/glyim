//@ mode: compile-pass
//@ feature: COMPILER-BCK-MOVE-ANALYSIS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Bag { items: Vec<i32> }
fn take(b: Bag) -> i32 { b.items.len() as i32 }
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    take(a)
}
