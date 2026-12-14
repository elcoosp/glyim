//@ mode: compile-pass
//@ feature: RUNTIME-FFI-ATOMIC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 { let a = AtomicUsize::new(5); a.fetch_add(1, Ordering::SeqCst) as i32 }
