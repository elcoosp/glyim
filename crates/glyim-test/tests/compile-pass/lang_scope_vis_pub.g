// `pub` on items and fields is accepted throughout the crate.
//@ mode: compile-pass
//@ feature: LANG-SCOPE-VIS-PUB, TOOL-TEST-COMPILE-PASS
//@ backends: gam
pub struct Point { pub x: i32, y: i32 }
pub fn make(x: i32) -> Point { Point { x: x, y: 0 } }
fn main() -> i32 { make(4).x }
