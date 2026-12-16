// Float comparison impls from cmp.g: f32/f64 implement PartialEq and
// PartialOrd (but not Eq/Ord, since NaN is unordered), so `partial_cmp`
// answers Less/Greater/Equal for ordered pairs and None for NaN.
// Returns 42 only if every check passes.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-CMP, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = 1.5f64;
    let b = 2.5f64;
    match a.partial_cmp(&b) {
        Some(Ordering::Less) => {}
        _ => return 1,
    }
    match b.partial_cmp(&a) {
        Some(Ordering::Greater) => {}
        _ => return 2,
    }
    match a.partial_cmp(&1.5) {
        Some(Ordering::Equal) => {}
        _ => return 3,
    }
    let nan = 0.0f64 / 0.0f64;
    match nan.partial_cmp(&a) {
        None => {}
        _ => return 4,
    }
    if !a.eq(&1.5) { return 5; }
    let c = 1.5f32;
    match c.partial_cmp(&2.5) {
        Some(Ordering::Less) => {}
        _ => return 6,
    }
    let nan32 = 0.0f32 / 0.0f32;
    match nan32.partial_cmp(&c) {
        None => {}
        _ => return 7,
    }
    if !c.eq(&1.5) { return 8; }
    42
}
