// COMPILER-FRONT-CST-ROUNDTRIP negative: the missing semicolon after the
// `let` is a parse-level error (P0001) reported from the CST, so the
// round-trip front end must reject, not silently repair, the source.
//@ mode: compile-fail
//@ expect-error-code: P0001
//@ feature: COMPILER-FRONT-CST-ROUNDTRIP, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() { let x = 1 } //~ ERROR expected ';' after let statement
//~| ERROR expected ';' after let statement
