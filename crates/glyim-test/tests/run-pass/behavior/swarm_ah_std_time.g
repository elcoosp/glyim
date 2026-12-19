// The `time` module is part of the assembled stdlib: Duration is
// constructed at each precision and its accessors agree with the inputs.
// Returns 42 only if every conversion round-trips.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-TIME, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let d = Duration::from_secs(42);
    if d.as_secs() != 42 { return 1; }
    let m = Duration::from_millis(1500);
    if m.as_millis() != 1500 { return 2; }
    if m.as_secs() != 1 { return 3; }
    if m.subsec_millis() != 500 { return 4; }
    let u = Duration::from_micros(2500);
    if u.as_micros() != 2500 { return 5; }
    42
}
