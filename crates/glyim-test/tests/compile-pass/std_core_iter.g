//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-ITER, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let s: &[i32] = &[10, 20, 30];
    let mut it = s.iter();
    match it.next() { Some(x) => *x, None => 0 }
}
