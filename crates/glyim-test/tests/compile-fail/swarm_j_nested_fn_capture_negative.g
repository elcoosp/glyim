// LANG-SYN-NESTED-FN: nested `fn` items are plain items (Rust
// semantics) — they do NOT capture the enclosing environment, so
// referencing the enclosing local `x` inside one is an unresolved name.
//@ mode: compile-fail
//@ feature: LANG-SYN-NESTED-FN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let x = 41;
    fn inc() -> i32 { x + 1 } //~ ERROR unresolved name `x`
    inc()
}
