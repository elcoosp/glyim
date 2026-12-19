// Run-pass rung (L3) for TOOL-CLI-OPT-BISECT: `--opt-bisect-limit=0` stops the
// -O2 MIR pass plan before any pass runs, and the program still executes to
// its expected value under the interpreter.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: -O2 --opt-bisect-limit=0
//@ feature: TOOL-CLI-OPT-BISECT, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let mut acc = 0;
    for n in [1, 2, 3].iter() { acc = acc + *n; }
    36 + acc
}
