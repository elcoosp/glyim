// Run-pass rung (L3) for STD-CORE-DEFAULT: every annotated `Default::default()`
// resolves to the matching impl and yields that type's default value
// (i32 == 0, bool == false, u8 == 0, Option<T> == None).
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-DEFAULT, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let n: i32 = Default::default();
    let b: bool = Default::default();
    let u: u8 = Default::default();
    let o: Option<i32> = Default::default();
    let mut code = 0;
    if n != 0 { code = code + 1; }
    if b { code = code + 2; }
    if u != 0 { code = code + 4; }
    if o.is_some() { code = code + 8; }
    if code == 0 { 42 } else { code }
}
