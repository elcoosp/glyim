// Compile-pass companion for the primitive associated-constant table:
// every width's MAX/MIN must type-check as a literal of that primitive
// type (plus float INFINITY/NAN), with no execution.
//@ mode: compile-pass
//@ feature: LANG-TY-PRIMITIVES, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn ints() -> i128 {
    let a: i8 = i8::MAX;
    let b: i16 = i16::MIN;
    let c: i32 = i32::MAX;
    let d: i64 = i64::MIN;
    let e: i128 = i128::MIN;
    let f: isize = isize::MAX;
    (a as i128) + (b as i128) + (c as i128) + (d as i128) + e + (f as i128)
}
fn uints() -> u128 {
    let a: u8 = u8::MAX;
    let b: u16 = u16::MIN;
    let c: u32 = u32::MAX;
    let d: u64 = u64::MIN;
    let e: u128 = u128::MAX;
    let f: usize = usize::MAX;
    (a as u128) + (b as u128) + (c as u128) + (d as u128) + e + (f as u128)
}
fn floats() -> f64 {
    let a: f32 = f32::MAX;
    let b: f32 = f32::MIN;
    let c: f64 = f64::INFINITY;
    let d: f64 = f64::NAN;
    (a as f64) + (b as f64) + c + d
}
fn main() -> i32 {
    let _ = ints();
    let _ = uints();
    let _ = floats();
    0
}
