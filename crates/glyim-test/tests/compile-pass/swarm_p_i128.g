// i128/u128 primitive types in type positions: locals, struct fields,
// function signatures, and casts across the 64-bit boundary.
//@ mode: compile-pass
//@ feature: LANG-TY-PRIMITIVES, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Wide { signed: i128, unsigned: u128 }
fn widen(x: i64) -> i128 { x as i128 }
fn narrow(x: u128) -> u64 { x as u64 }
fn total(w: Wide) -> i128 { w.signed + 1i128 }
fn main() {
    let a: i128 = 9223372036854775808i128;
    let b: u128 = 340282366920938463463374607431768211455u128;
    let w = Wide { signed: a, unsigned: b };
    let _ = widen(-1i64);
    let _ = narrow(b);
    let _ = total(w);
}
