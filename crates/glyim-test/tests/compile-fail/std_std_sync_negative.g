// Compile-fail rung (L2) for STD-STD-SYNC: a `Mutex<i32>` guard derefs to
// `i32`, so binding it to a `bool` is a hard type error. Final-line
// annotation because `--with-stdlib` shifts line numbers.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: STD-STD-SYNC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let m = Mutex::new(41); let g = m.lock(); let v: bool = *g; v as i32 } //~ ERROR mismatched types