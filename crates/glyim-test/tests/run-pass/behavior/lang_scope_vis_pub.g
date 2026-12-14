// A `pub` constructor builds a `pub` field; the field reads back as 4.
//@ mode: run-pass
//@ expect-exit: 4
//@ feature: LANG-SCOPE-VIS-PUB, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
pub struct Point { pub x: i32, y: i32 }
pub fn make(x: i32) -> Point { Point { x: x, y: 0 } }
fn main() -> i32 { make(4).x }
