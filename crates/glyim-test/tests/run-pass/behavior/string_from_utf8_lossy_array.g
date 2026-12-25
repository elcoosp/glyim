// `String::from_utf8_lossy(&[u8; N])`: an `&array` receiver lowers to a bare
// pointer (not a `{ptr, i64}` fat pointer), so the length must come from the
// array type. Regression for `env.g`'s `String::from_utf8_lossy(&buf)`.
//@ mode: run-pass
//@ expect-exit: 8
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-STRING, STD-ALLOC-STRING, RUNTIME-FFI-VECSTR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut buf = [0u8; 8];
    buf[0] = 97;
    buf[1] = 98;
    buf[2] = 99;
    let s = String::from_utf8_lossy(&buf);
    s.len() as i32
}
