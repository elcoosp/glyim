// HRTB binder syntax (`for<'a>`) is not accepted by the front end: the
// trait-solver HRTB machinery (COMPILER-SOLVE-HRTB) has no surface syntax,
// so a `for<'a>` type is rejected at parse time.
//@ mode: compile-fail
//@ expect-error-code: P0001
//@ feature: COMPILER-SOLVE-HRTB, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
type T = for<'a>; //~ ERROR expected type, found KwFor
//~| ERROR expected Semicolon, found Lt
//~| ERROR expected item, found Lt
//~| ERROR expected type, found KwFor
//~| ERROR expected Semicolon, found Lt
//~| ERROR expected item, found Lt
fn main() {}
