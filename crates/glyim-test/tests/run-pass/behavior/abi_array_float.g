// CODEGEN-LLVM-OBJ evidence: array-by-value and f64 parameters/returns
// through the LLVM ABI lowering. sum3 = 42, vol(2.0) as i32 = 12.
//@ mode: run-pass
//@ expect-exit: 54
//@ feature: CODEGEN-LLVM-OBJ, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn sum3(xs: [i32; 3]) -> i32 { xs[0] + xs[1] + xs[2] }
fn vol(r: f64) -> f64 { r * r * 3.0 }
fn main() -> i32 { sum3([10, 20, 12]) + (vol(2.0) as i32) }
