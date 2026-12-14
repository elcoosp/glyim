//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-CLOSURE-MOVE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Bag { items: Vec<i32> }
fn take(b: Bag) -> i32 { b.items.len() as i32 }
fn main() -> i32 {
    let a = Bag { items: Vec::new() };
    let f = move || -> i32 { a.items.len() as i32 };
    let n = take(a); //~ ERROR use of moved value
    n + f()
}
