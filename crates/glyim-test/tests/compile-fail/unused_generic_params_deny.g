// §3.5.30 framework: `-D unused_generics` promotes the warning to error.
// CT-5 negative fixture for T0002 (generic late-stage type error): the
// deny promotion of the post-monomorphization unused-generic-params
// check mints the registered late-stage code.
//@ mode: compile-fail
//@ compile-flags: -D unused_generics
//@ expect-error-code: T0002
//@ feature: COMPILER-MONO-POLYMORPHIZE, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn unused<T>() -> i32 { //~ ERROR unused generic parameter
    42
}

fn main() -> i32 {
    unused::<i32>() - 42
}
