//@ mode: compile-fail
//@ feature: TOOL-TEST-UI, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Point { x: i32, y: i32 }
fn main() {
    let p = Point { x: 1 }; //~ ERROR missing field
}
