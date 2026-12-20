// Exercises the `--error-format json` CLI path end to end: the flag is
// forwarded to the compiler driver and a valid program must still compile
// and run with no diagnostic emitted (the JSON formatter is only reached
// when there is something to print).
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --error-format json
//@ feature: TOOL-CLI-DIAG-JSON, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 { 42 }
