//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-MEM, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let m = mem::MaybeUninit::new(5);
    let v = unsafe { m.assume_init() };
    v
}
