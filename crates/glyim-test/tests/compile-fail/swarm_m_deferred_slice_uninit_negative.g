// Companion to swarm_m_deferred_slice.g: reading a deferred slice
// leaf before assignment is a compile error (definite
// initialization, B0001), not a runtime uninitialized read. The
// leaf locals are StorageLive'd by the declaration, so borrowck
// tracks them as candidates.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: LANG-SYN-LET, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let [a, b]: [i32; 2];
    a = 20;
    a + b //~ ERROR uninitialized
}
