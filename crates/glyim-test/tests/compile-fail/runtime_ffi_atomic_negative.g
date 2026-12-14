//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: RUNTIME-FFI-ATOMIC, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let a = AtomicUsize::new(5);
    a.store(true, Ordering::SeqCst); //~ ERROR mismatched types
    0
}
