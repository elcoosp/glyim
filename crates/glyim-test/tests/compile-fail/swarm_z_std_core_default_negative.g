// Compile-fail rung (L2) for STD-CORE-DEFAULT: the selected `Self` must be
// the annotated type, so a `bool` default returned where `i32` is expected is
// still rejected. Annotation on the final line: --with-stdlib shifts
// diagnostic lines (see compiler_layout_size_align_negative.g).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-DEFAULT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 { let b: bool = Default::default(); b } //~ ERROR mismatched types