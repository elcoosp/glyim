//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-UNSAFECELL, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let c = UnsafeCell::new(9);
    let v = unsafe { *c.get() };
    v
}
