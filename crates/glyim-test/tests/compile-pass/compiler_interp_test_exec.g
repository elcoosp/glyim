//@ mode: compile-pass
//@ feature: COMPILER-INTERP-TEST-EXEC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Guard { _marker: i32 }
impl Drop for Guard {
    fn drop(&mut self) {}
}
fn hold<T>(x: T) -> i32 {
    let _y: T = x;
    0
}
fn main() -> i32 {
    let _g = hold(Guard { _marker: 0 });
    hold(3i32)
}
