// GAP-0009 regression fixture (was the strict-xfail witness
// `run-pass/behavior/const_prop_div_zero_silent_opt2_known_gap.g`):
// constant propagation must DECLINE to fold a division/remainder by
// zero, leaving the operation in the MIR so the runtime panics at
// `-O2` exactly as it does at `-O0` (exit 101 through the
// interpreter). Class-level defence: the unit tests in
// `crates/glyim-opt/src/constant_prop.rs`
// (`div_rem_by_zero_decline_to_fold`) plus the M4.8 per-operator
// oracle sweep over every operator × opt level.
//@ mode: run-fail
//@ expect-exit: 101
//@ feature: COMPILER-OPT-CONST-PROP, TOOL-TEST-RUN-FAIL
//@ backends: gam
//@ compile-flags: --opt-level=2
fn main() -> i32 {
    let c = 5 / 0;
    return c;
}
