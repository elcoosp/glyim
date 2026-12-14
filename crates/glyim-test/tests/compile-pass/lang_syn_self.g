//@ mode: compile-pass
//@ feature: LANG-SYN-SELF, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct W { r: i32 }
impl W {
    fn get(&self) -> i32 { self.r }
}
fn main() -> i32 {
    let w = W { r: 42 };
    w.get()
}
