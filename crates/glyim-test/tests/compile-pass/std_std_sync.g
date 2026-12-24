// Compile-pass rung (L1/L2) for STD-STD-SYNC: `Mutex::new`, `lock` and
// `try_lock` type-check with the assembled stdlib.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-SYNC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let m = Mutex::new(41);
    let guard = m.lock();
    let value = *guard;
    if m.try_lock().is_some() { value } else { 0 }
}
