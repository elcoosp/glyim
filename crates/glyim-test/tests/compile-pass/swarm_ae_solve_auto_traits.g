// COMPILER-SOLVE-AUTO-TRAITS: `i32` is `Send`, so the auto-trait bound on
// `needs_send` is discharged by the trait solver during checking.
//@ mode: compile-pass
//@ feature: COMPILER-SOLVE-AUTO-TRAITS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn needs_send<T: Send>(x: T) -> T { x }
fn main() -> i32 { needs_send(42) }
