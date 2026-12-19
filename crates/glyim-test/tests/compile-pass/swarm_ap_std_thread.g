// Compile-pass rung (L1) for the assembled thread module.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-THREAD, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let id = thread::current_id();
    thread::yield_now();
    if id.to_u64() >= 0 { 42 } else { 1 }
}
