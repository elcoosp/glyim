// `str::from_utf8(&[u8]) -> Result<&str, E>`: the builtin must be callable
// through the associated-function path (the interpreter previously had no
// arm for it and panicked "function not found"), and the output-only error
// parameter `E` must be freshened to an inference variable instead of
// reaching codegen as a rigid `Param`.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let mut v: Vec<u8> = Vec::new();
    v.push(104);
    v.push(105);
    // Unannotated call: `E` is unconstrained and must not stay rigid.
    let discarded = str::from_utf8(v.as_slice());
    let _ = discarded;
    match str::from_utf8(v.as_slice()) {
        Result::Ok(s) => s.len() as i32 + 40,
        Result::Err(_) => 1,
    }
}
