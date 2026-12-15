// STD-CORE-CONVERT: ToString conversion via to_string() on a primitive
// resolves and behaves under the assembled stdlib.
//@ mode: run-pass
//@ expect-exit: 0
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CONVERT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let s = 42.to_string();
    if s.as_str().len() == 2 { 0 } else { 1 }
}
