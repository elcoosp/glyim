// STD-CORE-RESULT: Result predicates and unwraps (is_ok/is_err/unwrap/
// unwrap_err) resolve and behave under the assembled stdlib.
//@ mode: run-pass
//@ expect-exit: 0
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-RESULT, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn f() -> Result<i32, i32> { Ok(41) }
fn main() -> i32 {
    let r = f();
    if !r.is_ok() { return 1; }
    if r.unwrap() + 1 != 42 { return 2; }
    let e: Result<i32, i32> = Err(7);
    if !e.is_err() { return 3; }
    if e.unwrap_err() != 7 { return 4; }
    0
}
