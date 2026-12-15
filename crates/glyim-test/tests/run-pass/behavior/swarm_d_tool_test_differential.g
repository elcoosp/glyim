// TOOL-TEST-DIFFERENTIAL: a backend-neutral arithmetic program whose
// observable result (exit 0) is comparable across backends.
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: TOOL-TEST-DIFFERENTIAL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn add(a: i32, b: i32) -> i32 { a + b }
fn main() -> i32 {
    if add(20, 22) == 42 { 0 } else { 1 }
}
