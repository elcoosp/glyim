// CT-5 negative fixture for X0000 (internal / lint code): the default
// `unsafe_fn_call` lint warns (X0000, Warning severity) when an unsafe
// function is called outside an `unsafe` block. The program also has a
// type error so the fixture is compile-fail; both diagnostics are
// annotated, and the X0000 code is pinned by the code directive.
//@ mode: compile-fail
//@ expect-error-code: X0000
//@ feature: LANG-SYN-UNSAFE-BLOCK, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
unsafe fn danger() -> i32 { 1 }
fn main() -> i32 {
    let x = danger(); //~ WARNING call to unsafe function
    let y: bool = true;
    x + y //~ ERROR mismatched types
}
