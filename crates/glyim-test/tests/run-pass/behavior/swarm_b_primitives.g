// Primitive types across the implemented widths (i8..i64,
// u8..u64, usize/isize), plus bool, f64, char and unit, cast (or
// branched) to i32 and summed: 2+3+5+7+11+13+17+19+23+29+1+2+1 = 133.
//@ mode: run-pass
//@ expect-exit: 133
//@ feature: LANG-TY-PRIMITIVES, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn unit() -> () { () }
fn main() -> i32 {
    let a: i8 = 2;
    let b: i16 = 3;
    let c: i32 = 5;
    let d: i64 = 7;
    let e: u8 = 11;
    let f: u16 = 13;
    let g: u32 = 17;
    let h: u64 = 19;
    let i: usize = 23;
    let j: isize = 29;
    let k: bool = true;
    let l: f64 = 2.5;
    let m: char = 'A';
    let _u: () = unit();
    (a as i32) + (b as i32) + (c as i32) + (d as i32) + (e as i32)
        + (f as i32) + (g as i32) + (h as i32) + (i as i32) + (j as i32)
        + (if k { 1 } else { 0 }) + (l as i32) + ((m as i32) - 64)
}
