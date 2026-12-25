// RG-21 stdlib item coverage: std::time public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-TIME, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_instant(_i: Instant) {}
fn probe_system_time(_t: SystemTime) {}
fn probe_unix_epoch() { let _e = UNIX_EPOCH; }
fn probe_since_epoch() { let _d = time::system_time_since_epoch(); }
fn main() -> i32 {
    0
}
