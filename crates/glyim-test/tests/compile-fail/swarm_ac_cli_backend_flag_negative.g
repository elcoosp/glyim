//~ ERROR invalid value for --backend
//@ mode: compile-fail
//@ compile-flags: --backend definitely-not-a-backend
//@ expect-error-code: P0001
//@ feature: TOOL-CLI-BACKEND-FLAG, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    0
}
