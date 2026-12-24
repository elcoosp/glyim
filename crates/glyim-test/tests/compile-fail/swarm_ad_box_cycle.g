// A genuinely by-value recursive struct is infinitely sized and must still
// be diagnosed. (`Box<T>` itself is a pointer, so `Option<Box<N>>` is
// finite — see run-pass/behavior/box_pointer_recursive.g.)
//~ ERROR recursive type has infinite size
//@ mode: compile-fail
//@ needs-llvm
//@ expect-error-code: T0001
//@ feature: COMPILER-LAYOUT-SIZE-ALIGN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct N {
    next: N,
}
fn main() -> i32 {
    let _n = N { next: loop {} };
    0
}
