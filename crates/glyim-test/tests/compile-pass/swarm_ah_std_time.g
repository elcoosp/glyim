// Compile-pass rung (L1) for STD-STD-TIME.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-TIME, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let d = Duration::from_secs(42);
    if d.as_secs() != 42 { return 1; }
    let m = Duration::from_millis(1500);
    if m.as_millis() != 1500 { return 2; }
    42
}
