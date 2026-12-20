// A generic parameter that appears only in a free function's return type is
// constrained by the expected type at the call site: `make_none()` under
// `Option<i32>` must instantiate `T = i32` instead of leaving the rigid
// `Param(T)` for the caller's annotation unify to reject.
//@ mode: compile-pass
//@ feature: COMPILER-TI-BIDI, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn make_none<T>() -> Option<T> {
    Option::None
}

fn main() -> i32 {
    let o: Option<i32> = make_none();
    match o {
        Option::Some(v) => v,
        Option::None => 0,
    }
}
