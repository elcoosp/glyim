//@ mode: compile-pass
//@ feature: STD-CORE-OPS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct G { v: i32 }
impl Drop for G {
    fn drop(&mut self) {}
}
fn main() -> i32 {
    let _g = G { v: 1 };
    1
}
