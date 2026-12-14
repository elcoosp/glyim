// `env!` reads a compile-time environment variable.
//@ mode: compile-pass
//@ feature: LANG-MACRO-BUILTIN-ENV, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let p = env!("PATH");
    0
}
