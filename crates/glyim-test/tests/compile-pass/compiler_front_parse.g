//@ mode: compile-pass
//@ feature: COMPILER-FRONT-PARSE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let x = 2;
    match x {
        1 => 10,
        _ => 20,
    }
}
