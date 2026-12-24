// A raw-pointer argument to an extern fn must match the declared
// pointee type, not merely be some pointer: `*const u64` or `&u64`
// where `*const u32` is declared is a provable type mismatch.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-EXTERN-BLOCK, COMPILER-TI-UNIFICATION, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
extern "C" {
    fn takes_u32(p: *const u32) -> i32;
}
fn main() -> i32 {
    let w: u64 = 1;
    let p: *const u64 = &w;
    takes_u32(p); //~ ERROR mismatched types
    takes_u32(&w); //~ ERROR mismatched types
    0
}
