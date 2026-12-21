//~ ERROR invalid value for --emit
//@ mode: compile-fail
//@ compile-flags: --emit definitely-not-a-kind
//@ expect-error-code: P0001
//@ feature: TOOL-CLI-EMIT-FLAGS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    0
}
