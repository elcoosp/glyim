// Compile-pass rung (L1) for LANG-TY-PRIMITIVES: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ feature: LANG-TY-PRIMITIVES, TOOL-TEST-COMPILE-PASS
//@ backends: gam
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
