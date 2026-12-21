//~ ERROR recursive type has infinite size
//@ mode: compile-fail
//@ needs-llvm
//@ expect-error-code: T0001
//@ feature: COMPILER-LAYOUT-SIZE-ALIGN, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct N {
    next: Option<Box<N>>,
}
fn main() -> i32 {
    let _n = N {
        next: Option::None,
    };
    0
}
