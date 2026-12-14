//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: RUNTIME-FFI-VECSTR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let mut v = Vec::new();
    v.push(104u8);
    v.push(105u8);
    let s = String::from_utf8(v);
    if s.is_ok() { 1 } else { 0 }
}
