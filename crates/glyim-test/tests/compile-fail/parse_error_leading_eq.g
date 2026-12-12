// CT-5 negative fixture for P0001 (parse error): the `let` pattern is
// missing, so the parser rejects the `=` and then the statement. Pins
// the registered code the `--explain P0001` surface documents.
//
// The expectations are declared twice with the continuation form
// because the harness legitimately surfaces each parse finding twice
// (the expansion pre-parse and the pipeline's own re-parse of the same
// source both reject it, and the harness does not dedup them).
//@ mode: compile-fail
//@ expect-error-code: P0001
//@ feature: COMPILER-FRONT-PARSE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() {
    let = 1; //~ ERROR expected pattern
    //~| ERROR expected ';' after let statement
    //~| ERROR expected pattern
    //~| ERROR expected ';' after let statement
}
