//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: COMPILER-BCK-MOVE-ANALYSIS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Bag { items: Vec<i32> }
fn take(b: Bag) -> i32 { b.items.len() as i32 }
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    let _b = a;
    take(a) //~ ERROR use of moved value
}
