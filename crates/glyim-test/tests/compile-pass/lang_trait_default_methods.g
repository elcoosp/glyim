//@ mode: compile-pass
//@ feature: LANG-TRAIT-DEFAULT-METHODS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait T { fn m(&self) -> i32 { 100 } }
struct P { n: i32 }
impl T for P { }
fn main() -> i32 {
    let p = P { n: 5 };
    p.m()
}
