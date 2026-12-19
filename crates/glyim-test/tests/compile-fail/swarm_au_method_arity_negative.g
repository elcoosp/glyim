// Arity of a method call is checked against the resolved method's declared
// signature. `Drop::drop` takes only the receiver, so the extra `true`
// argument must be rejected at typeck: the interpreter previously ICEd on the
// out-of-range argument index and LLVM silently ignored the extra argument.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-TRAIT-DEF, STD-CORE-OPS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct G {}
impl Drop for G { fn drop(&mut self) {} }
fn main() { let g = G {}; g.drop(true); } //~ ERROR this method takes 1 argument but 2 were supplied
