// Compile-pass rung (L1) for STD-CORE-RESULT: the run-pass fixture's program
// compiles cleanly.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-RESULT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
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
