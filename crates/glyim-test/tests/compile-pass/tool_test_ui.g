//@ mode: compile-pass
//@ feature: TOOL-TEST-UI, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Point { x: i32, y: i32 }
fn main() {
    let p = Point { x: 1, y: 2 };
    let _ = p.x + p.y;
}
