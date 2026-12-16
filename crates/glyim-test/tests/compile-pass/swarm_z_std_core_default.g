// Compile-pass rung (L1) for STD-CORE-DEFAULT: `Default::default()` must
// select the impl matching the annotated expected type. Previously an
// empty/unknown `Self` was instantiated and the first registered impl (`()`)
// won, so `let n: i32 = Default::default();` reported `() vs i32`.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-DEFAULT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn int_default() -> i32 {
    Default::default()
}
fn main() -> i32 {
    let n: i32 = Default::default();
    let b: bool = Default::default();
    let u: u8 = Default::default();
    let o: Option<i32> = Default::default();
    if n != 0 || b || u != 0 || o.is_some() {
        return 1;
    }
    int_default()
}
