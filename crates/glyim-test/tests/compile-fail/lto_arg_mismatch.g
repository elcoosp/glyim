// CODEGEN-LLVM-LTO negative fixture (L2 evidence): a scalar argument
// where the composite parameter is expected is a hard type error —
// never a silently mislinked cross-CGU call.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: CODEGEN-LLVM-LTO, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Pair { a: i32, b: i32 }
fn add(p: Pair) -> i32 { p.a + p.b }
fn main() -> i32 {
    add(42) //~ ERROR mismatched types
}
